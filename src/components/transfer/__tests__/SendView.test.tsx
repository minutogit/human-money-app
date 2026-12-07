import { Buffer } from 'node:buffer';
import { render, screen, waitFor, fireEvent, within } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { SendView } from '../SendView';
import { SendConfirmPanel } from '../SendConfirmPanel';
import { sendReducer, initialSendState } from '../sendTransferHelpers';
import { evaluateWalletSyncAlert } from '../../../utils/walletSyncAlert';
import { invalidateContactResolverCache } from '../../../hooks/useContactResolver';
import { invoke } from '@tauri-apps/api/core';
import { VoucherSummary, VoucherStandardInfo, Contact, AppConfigDto } from '../../../types';
import { UiModeProvider } from '../../../context/UiModeContext';

const { mockNavigate } = vi.hoisted(() => ({
  mockNavigate: vi.fn(),
}));

// Mock the Tauri API
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
  },
}));

vi.mock('../../../context/SessionContext', () => ({
  useSession: () => ({
    protectAction: vi.fn((callback) => callback('test-password')),
    profileName: 'Test Profile',
  }),
  useOptionalSession: () => null,
}));

vi.mock('../../../context/NavigationContext', () => ({
  useNavigation: () => ({
    navigate: mockNavigate,
    goBack: vi.fn(),
    appState: { view: 'send_vouchers' },
  }),
}));

describe('SendView Component (FreeTaler Standard)', () => {
  const mockVouchers: VoucherSummary[] = [
    {
      localInstanceId: 'voucher1',
      status: 'active',
      validUntil: '2025-12-31',
      creatorId: 'did:key:z123',
      description: 'FreeTaler voucher',
      currentAmount: '100.00',
      unit: 'Taler',
      rawStandardName: 'FreeTaler',
      voucherStandardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
      transactionCount: 0,
      signaturesCount: 0,
      hasCollateral: false,
      isTestVoucher: false,
      displayCurrency: 'Taler',
      displayStandardName: 'FreeTaler',
      allowPartialTransfers: true,
    },
  ];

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

  const mockContacts: Contact[] = [
    {
      did: 'did:key:z456',
      profile: {
        id: 'did:key:z456',
        firstName: 'Jane',
        lastName: 'Smith',
      },
      tags: ['friend'],
      addedAt: '2024-01-01',
    },
  ];

  const mockConfig: AppConfigDto = {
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

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve(mockVouchers);
      }
      if (cmd === 'get_user_id') {
        return Promise.resolve('did:key:z789');
      }
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'get_contacts') {
        return Promise.resolve(mockContacts);
      }
      if (cmd === 'get_active_asset_classes') {
        return Promise.resolve([
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: false,
            displayStandardName: 'FreeTaler',
            displayCurrency: 'Taler',
          },
        ]);
      }
      if (cmd === 'get_user_profile') {
        return Promise.resolve({
          organization: 'Test Org',
          firstName: 'Test',
          lastName: 'User',
        });
      }
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '1');
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5000,
              breakdown: {
                sBoomerang: 0,
                sEigen: 0,
                sAge: 0,
                sChain: 0,
                sFit: 0,
                sWot: 5000,
              },
              reason: 'greedy',
              amount: mockVouchers[0].currentAmount,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: target,
          target,
          needsSplit: true,
          planReason: 'greedy',
          minRecipientTrustPercent: 100,
        });
      }
      return Promise.resolve(undefined);
    });
  });

  it('renders form fields for sending', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument();
      expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument();
    });
  });

  it('loads vouchers and contacts on mount', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalled();
    });
  });

  it('formats amount in voucher list according to standard precision', async () => {
    const customVoucher: VoucherSummary = {
      ...mockVouchers[0],
      localInstanceId: 'precision-test',
      currentAmount: '100.1234',
      voucherStandardUuid: 'uuid-2',
      displayStandardName: 'PrecisionStd',
    };
    const customStandard: VoucherStandardInfo = {
      id: 'precision_std',
      displayName: 'PrecisionStd',
      content: 'name = "PrecisionStd"\nuuid = "uuid-2"\namount_decimal_places = 2',
    };

    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve([customVoucher]);
      if (cmd === 'get_voucher_standards') return Promise.resolve([customStandard]);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') return Promise.resolve([{
        standardUuid: 'uuid-2',
        isTestVoucher: false,
        displayStandardName: 'PrecisionStd',
        displayCurrency: 'Taler',
      }]);
      if (cmd === 'get_user_profile') return Promise.resolve({});
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => expect(screen.getAllByText(/PrecisionStd/i).length).toBeGreaterThan(0));
    fireEvent.click(screen.getByTestId('manual-voucher-selection-toggle'));
    expect(await screen.findByText(/100.12/)).toBeInTheDocument();
    expect(screen.queryByText('100.1234')).not.toBeInTheDocument();
  });

  it('translates BackendError correctly instead of showing [object Object]', async () => {
    const backendError = {
      code: 'error.validation.insufficientFunds',
      message: 'Insufficient funds: Needed: 100, Available: 50',
      details: {
        needed: '100',
        available: '50',
      },
    };

    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve(mockVouchers);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') {
        return Promise.resolve([
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: false,
            displayStandardName: 'FreeTaler',
            displayCurrency: 'Taler',
          },
        ]);
      }
      if (cmd === 'get_user_profile') {
        return Promise.resolve({
          organization: 'Test Org',
          firstName: 'Test',
          lastName: 'User',
        });
      }
      if (cmd === 'create_transfer_bundle') {
        return Promise.reject(backendError);
      }
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    // Type recipient ID
    const recipientInput = await screen.findByRole('textbox', { name: /User ID/i });
    fireEvent.change(recipientInput, { target: { value: 'did:key:z456' } });

    // Expand manual voucher selection and click on the voucher card to select it
    fireEvent.click(await screen.findByTestId('manual-voucher-selection-toggle'));
    const freetalerVouchers = await screen.findAllByText('FreeTaler');
    const freetalerVoucher = freetalerVouchers[freetalerVouchers.length - 1];
    fireEvent.click(freetalerVoucher);

    // Click "Send Vouchers" (transfer.sendVoucher)
    const sendButton = await screen.findByRole('button', { name: /Send Vouchers/i });
    fireEvent.click(sendButton);

    // Click "Execute" in the confirmation modal
    const executeButton = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(executeButton);

    // Assert that the feedback message is displayed and contains the translated error
    // In en.json: "transfer.transferFailed": "Transfer failed: {{error}}"
    // and "error.validation.insufficientFunds": "Insufficient funds. Needed: {{needed}}, Available: {{available}}."
    // So the translation for the whole message should be:
    // "Transfer failed: Insufficient funds. Needed: 100, Available: 50"
    await waitFor(() => {
      const feedbackAlert = screen.getByText(/Transfer failed:/i);
      expect(feedbackAlert).toBeInTheDocument();
      expect(feedbackAlert.textContent).toContain('Insufficient funds. Needed: 100, Available: 50');
      expect(feedbackAlert.textContent).not.toContain('[object Object]');
    });
  });

  it('should strip whitespace from recipient ID on input', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());
    const recipientInput = screen.getByRole('textbox', { name: /User ID/i });
    fireEvent.change(recipientInput, { target: { value: 'did:key:z456 \t\n' } });
    await waitFor(() => {
      expect(recipientInput).toHaveValue('did:key:z456');
    });
  });

  it('parses standard TOML definitions into standardsDict', async () => {
    let parsedTomlContent = '';
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve(mockVouchers);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') return Promise.resolve([]);
      if (cmd === 'get_user_profile') return Promise.resolve(null);
      if (cmd === 'parse_standard_toml') {
        parsedTomlContent = String(args?.tomlContent || '');
        return Promise.resolve({
          immutable: {
            identity: { uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde', name: 'FreeTaler', abbreviation: 'Taler' },
            features: { privacyMode: 'stealth' },
          },
        });
      }
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(parsedTomlContent).toContain('name = "FreeTaler"');
    });
  });

  it('applies payment request from recipient input preserving target amount', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());

    const recipientInput = screen.getByRole('textbox', { name: /User ID/i });
    const payUri = 'humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=42.50&std=FreeTaler&note=Honey';
    fireEvent.change(recipientInput, { target: { value: payUri } });

    await waitFor(() => {
      expect(recipientInput).toHaveValue('did:key:z6MkuRecipient99999999999999999999');
    });

    const targetAmountInput = screen.getByPlaceholderText('0.00');
    expect(targetAmountInput).toHaveValue(42.5);
    expect(screen.getByPlaceholderText(/note or reference/i)).toHaveValue('Honey');
  });

  it('sets target amount when initialVoucherId is provided', async () => {
    render(<UiModeProvider initialMode="expert"><SendView initialVoucherId="voucher1" /></UiModeProvider>);
    await waitFor(() => {
      const targetAmountInput = screen.getByPlaceholderText('0.00');
      expect(targetAmountInput).toHaveValue(100);
    });
  });

  it('shows error feedback on invalid payment request in recipient input', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());

    const recipientInput = screen.getByRole('textbox', { name: /User ID/i });
    fireEvent.change(recipientInput, { target: { value: 'humoco://pay?invalid=true' } });

    await waitFor(() => {
      expect(screen.getByText(/No valid payment request/i)).toBeInTheDocument();
    });
  });

  it('shows sender name input and does not display Anonymous when get_user_profile returns empty profile', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve(mockVouchers);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') {
        return Promise.resolve([
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: false,
            displayStandardName: 'FreeTaler',
            displayCurrency: 'Taler',
          },
        ]);
      }
      if (cmd === 'get_user_profile') {
        return Promise.resolve({});
      }
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    fireEvent.click(await screen.findByTestId('send-more-options-toggle'));
    fireEvent.click(await screen.findByTestId('edit-sender-name-btn'));

    await waitFor(() => {
      expect(screen.getByPlaceholderText(/Your name for the recipient/i)).toBeInTheDocument();
    });

    const senderInput = screen.getByPlaceholderText(/Your name for the recipient/i);
    expect(senderInput).toHaveValue('');

    const anonymousCheckbox = screen.getByRole('checkbox', { name: /Send anonymously/i });
    expect(anonymousCheckbox).not.toBeChecked();

    expect(screen.queryByText('Anonymous')).not.toBeInTheDocument();
    expect(screen.queryByText('transfer.anonymous')).not.toBeInTheDocument();
  });

  it('hides sender name input when sendAnonymously is checked and passes senderProfileName: null to create_transfer_bundle', async () => {
    let createBundleArgs: Record<string, unknown> | undefined;

    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve(mockVouchers);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') {
        return Promise.resolve([
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: false,
            displayStandardName: 'FreeTaler',
            displayCurrency: 'Taler',
          },
        ]);
      }
      if (cmd === 'get_user_profile') {
        return Promise.resolve({
          organization: 'Test Org',
          firstName: 'Test',
          lastName: 'User',
        });
      }
      if (cmd === 'create_transfer_bundle') {
        createBundleArgs = args;
        return Promise.resolve({
          bundleData: [1, 2, 3],
          bundleId: 'bundle-123',
          involvedSourcesDetails: [],
        });
      }
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    fireEvent.click(await screen.findByTestId('send-more-options-toggle'));
    // Fixed sender display is shown inside More Options until pencil icon is clicked
    await waitFor(() => {
      expect(screen.getByText('Test User')).toBeInTheDocument();
    });
    expect(screen.queryByPlaceholderText(/Your name for the recipient/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('edit-sender-name-btn'));

    await waitFor(() => {
      expect(screen.getByPlaceholderText(/Your name for the recipient/i)).toBeInTheDocument();
    });

    // Checkbox is initially unchecked, input is visible with default profile name
    const senderInput = screen.getByPlaceholderText(/Your name for the recipient/i);
    expect(senderInput).toHaveValue('Test User');

    const anonymousCheckbox = screen.getByRole('checkbox', { name: /Send anonymously/i });
    expect(anonymousCheckbox).not.toBeChecked();

    // Toggle anonymous checkbox to send anonymously
    fireEvent.click(anonymousCheckbox);
    expect(anonymousCheckbox).toBeChecked();

    // Sender name input should now be hidden and anonymous hint shown
    expect(screen.queryByPlaceholderText(/Your name for the recipient/i)).not.toBeInTheDocument();
    expect(screen.getByText(/Your name is hidden/i)).toBeInTheDocument();

    // Fill recipient ID
    const recipientInput = await screen.findByRole('textbox', { name: /User ID/i });
    fireEvent.change(recipientInput, { target: { value: 'did:key:z456' } });

    // Select voucher
    fireEvent.click(screen.getByTestId('manual-voucher-selection-toggle'));
    const freetalerVouchers = await screen.findAllByText('FreeTaler');
    fireEvent.click(freetalerVouchers[freetalerVouchers.length - 1]);

    // Click Send Vouchers
    const sendButton = await screen.findByRole('button', { name: /Send Vouchers/i });
    fireEvent.click(sendButton);

    // Confirm transfer
    const executeButton = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(executeButton);

    // Assert create_transfer_bundle was invoked with senderProfileName: null
    await waitFor(() => {
      expect(createBundleArgs).toEqual(
        expect.objectContaining({
          recipientId: 'did:key:z456',
          senderProfileName: null,
        }),
      );
    });
  });

  it('renders static currency badge for a single asset class without an ALL option', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(screen.getByTestId('currency-badge')).toHaveTextContent('FreeTaler');
    });
    expect(screen.queryByTestId('currency-select')).not.toBeInTheDocument();
    expect(screen.queryByRole('option', { name: 'All' })).not.toBeInTheDocument();

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    expect(amountInput).toBeInTheDocument();
    fireEvent.change(amountInput, { target: { value: '25' } });
    await waitFor(() => {
      expect(amountInput).toHaveValue(25);
      expect(screen.getByText(/1 Voucher Selected/i)).toBeInTheDocument();
    });
  });

  it('never mixes real and test vouchers of the same standard in selection', async () => {
    const mixedVouchers: VoucherSummary[] = [
      {
        ...mockVouchers[0],
        localInstanceId: 'real-voucher-1',
        currentAmount: '50.00',
        isTestVoucher: false,
        validUntil: '2026-12-31',
      },
      {
        ...mockVouchers[0],
        localInstanceId: 'test-voucher-1',
        currentAmount: '100.00',
        isTestVoucher: true,
        validUntil: '2026-06-30',
      },
    ];

    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve(mixedVouchers);
      if (cmd === 'get_user_id') return Promise.resolve('did:key:z789');
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
      if (cmd === 'get_active_asset_classes') {
        return Promise.resolve([
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: true,
            displayStandardName: 'FreeTaler (Test)',
            displayCurrency: 'Taler',
          },
          {
            standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            isTestVoucher: false,
            displayStandardName: 'FreeTaler',
            displayCurrency: 'Taler',
          },
        ]);
      }
      if (cmd === 'get_user_profile') return Promise.resolve({ firstName: 'Test', lastName: 'User' });
      return Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(document.getElementById('target-amount')).toBeInTheDocument();
    });

    // Type an amount greater than the single 50 real voucher: must NOT pull in test-voucher-1
    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '120' } });

    await waitFor(() => {
      expect(screen.getByText(/1 Voucher Selected/i)).toBeInTheDocument();
      // Only the 1 real voucher (50.00) is selected, not 2 (150.00)
      expect(screen.queryByText(/2 Vouchers Selected/i)).not.toBeInTheDocument();
      expect(screen.queryByText(/150[.,]00/)).not.toBeInTheDocument();
    });
  });

  it('APP-UX-09 P3 Simple Mode: hides sender card, raw recipient DID input, and collapses manual voucher selection', async () => {
    const { container } = render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);

    await waitFor(() => {
      expect(screen.getByTestId('quick-contact-did:key:z456')).toBeInTheDocument();
      expect(document.getElementById('target-amount')).toBeInTheDocument();
    });

    expect(screen.queryByText(/Your name for the recipient/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Send anonymously/i)).not.toBeInTheDocument();
    expect(document.getElementById('recipientId')).not.toBeInTheDocument();
    expect(screen.queryByPlaceholderText(/did:key:z/i)).not.toBeInTheDocument();
    expect(screen.getByTestId('manual-voucher-selection-toggle')).toBeInTheDocument();
    expect(container.textContent).not.toContain('did:key:');
  });

  it('APP-UX-09 P3 Simple Mode: quick contact + amount sends with profile senderProfileName', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'create_transfer_bundle') {
        return Promise.resolve({
          bundleData: [1, 2, 3],
          bundleId: 'bundle-123',
          involvedSourcesDetails: [],
        });
      }
      if (cmd === 'deposit_transfer_to_post') {
        return Promise.resolve({ msgId: 'm1', depositedTo: 1, errors: [] });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);

    const janeBtn = await screen.findByTestId('quick-contact-did:key:z456');
    fireEvent.click(janeBtn);

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '25' } });

    await screen.findByText(/1 Voucher Selected/i, undefined, { timeout: 2000 });

    const submitBtn = screen.getByRole('button', { name: /Send Vouchers/i });
    expect(submitBtn).not.toBeDisabled();
    fireEvent.click(submitBtn);

    const confirmBtn = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'create_transfer_bundle',
        expect.objectContaining({
          recipientId: 'did:key:z456',
          senderProfileName: 'Test User',
        })
      );
    });
  });

  it('warns instead of applying target amount when requested standard UUID is missing locally', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());

    const recipientInput = screen.getByRole('textbox', { name: /User ID/i });
    const payUri =
      'humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=42.50&std=11111111-1111-1111-1111-111111111111&stdName=SonnenTaler';
    fireEvent.change(recipientInput, { target: { value: payUri } });

    await waitFor(() => {
      expect(screen.getByText(/SonnenTaler/i)).toBeInTheDocument();
    });

    expect(recipientInput).toHaveValue('did:key:z6MkuRecipient99999999999999999999');
    const targetAmountInput = document.getElementById('target-amount') as HTMLInputElement;
    expect(targetAmountInput.value).toBe('');
  });

  it('still navigates to transfer_success with translated depositError when sync server deposit fails', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'create_transfer_bundle') {
        return Promise.resolve({
          bundleData: [1, 2, 3],
          bundleId: 'bundle-123',
          involvedSourcesDetails: [],
          l2Dispatch: [],
          postDepositError: {
            code: 'error.network.l2Offline',
            message: 'Sync server unreachable',
            details: {},
          },
        });
      }
      if (cmd === 'deposit_transfer_to_post') {
        return Promise.reject(new Error('deposit_transfer_to_post should not be called separately when depositToPost is atomic'));
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());
    fireEvent.change(screen.getByRole('textbox', { name: /User ID/i }), {
      target: { value: 'did:key:z456' },
    });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '25' } });
    await screen.findByText(/1 Voucher Selected/i, undefined, { timeout: 2000 });

    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers/i }));
    const confirmBtn = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'create_transfer_bundle',
        expect.objectContaining({
          depositToPost: true,
        }),
      );
    });
    expect(invoke).not.toHaveBeenCalledWith('deposit_transfer_to_post', expect.any(Object));
    expect(invoke).not.toHaveBeenCalledWith('save_transaction_record', expect.any(Object));
    expect(screen.queryByText(/Transfer failed/i)).not.toBeInTheDocument();

    await waitFor(
      () => {
        expect(mockNavigate).toHaveBeenCalledWith(
          expect.objectContaining({
            view: 'transfer_success',
            bundleId: 'bundle-123',
            depositedTo: 0,
            depositError: expect.any(String),
          })
        );
      },
      { timeout: 2500 }
    );
    const navArg = mockNavigate.mock.calls[0][0];
    expect(navArg.depositError).not.toBe('[object Object]');
  });

  it('displays dedicated splitChangePendingL2 message instead of generic validation failure', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'create_transfer_bundle') {
        return Promise.reject({
          code: 'error.validation.splitChangePendingL2',
          message: 'Validation Error: Security violation: Split change voucher is blocked by unresolved or conflicted parent intent',
          details: {},
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    await waitFor(() => expect(screen.getByRole('textbox', { name: /User ID/i })).toBeInTheDocument());
    fireEvent.change(screen.getByRole('textbox', { name: /User ID/i }), {
      target: { value: 'did:key:z456' },
    });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '25' } });
    await screen.findByText(/1 Voucher Selected/i, undefined, { timeout: 2000 });

    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers/i }));
    const confirmBtn = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(screen.getByText(/awaiting Layer 2 confirmation/i)).toBeInTheDocument();
    });
    expect(screen.queryByText(/Validation failed\./i)).not.toBeInTheDocument();
  });

  it('shows fixed sender display with pencil toggle and renders recipient WoT fit from prepare_transfer_plan', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_my_market_profile') {
        return Promise.resolve({
          published: true,
          profile: { firstName: 'Alice', lastName: 'Card', organization: '' },
        });
      }
      if (cmd === 'prepare_transfer_plan') {
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5100,
              breakdown: {
                sBoomerang: 0,
                sEigen: 0,
                sAge: 0,
                sChain: 0,
                sFit: 0,
                sWot: 5100,
              },
              reason: 'greedy',
              amount: '25.00',
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: '25.00',
          target: '25',
          needsSplit: true,
          planReason: 'greedy',
          minRecipientTrustPercent: 85,
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);

    fireEvent.click(await screen.findByTestId('send-more-options-toggle'));
    await waitFor(() => {
      expect(screen.getByText('Alice Card')).toBeInTheDocument();
    });
    expect(screen.queryByPlaceholderText(/Your name for the recipient/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('edit-sender-name-btn'));
    const senderInput = await screen.findByPlaceholderText(/Your name for the recipient/i);
    fireEvent.change(senderInput, { target: { value: 'Alice Custom' } });
    fireEvent.click(screen.getByTestId('save-sender-name-btn'));
    expect(screen.getByText('Alice Custom')).toBeInTheDocument();

    fireEvent.change(screen.getByTestId('recipient-search-input'), {
      target: { value: 'did:key:z999999999999' },
    });
    fireEvent.change(document.getElementById('target-amount') as HTMLInputElement, {
      target: { value: '25' },
    });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'prepare_transfer_plan',
        expect.objectContaining({
          isTestVoucher: false,
          recipientId: 'did:key:z999999999999',
        })
      );
      expect(screen.getByText(/Recipient knows issuer \(85%\)/i)).toBeInTheDocument();
    });
  });

  it('clears auto-selected vouchers immediately when target amount is cleared', async () => {
    const formattedZero = Number(0).toLocaleString(undefined, {
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    });
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    await waitFor(() => expect(screen.getByPlaceholderText('0.00')).toBeInTheDocument());

    const targetAmountInput = screen.getByPlaceholderText('0.00');
    fireEvent.change(targetAmountInput, { target: { value: '25' } });

    await waitFor(() => {
      expect(screen.getByText(/1 Voucher Selected/i)).toBeInTheDocument();
      expect(screen.queryByText(formattedZero)).not.toBeInTheDocument();
    });

    fireEvent.change(targetAmountInput, { target: { value: '' } });

    expect(screen.queryByText(/1 Voucher Selected/i)).not.toBeInTheDocument();
    expect(screen.getByText(formattedZero)).toBeInTheDocument();
  });

  it('allows humoco://pay URI to override initialVoucherId selection cleanly', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5000,
              breakdown: {
                sBoomerang: 0,
                sEigen: 0,
                sAge: 0,
                sChain: 0,
                sFit: 0,
                sWot: 5000,
              },
              reason: 'greedy',
              amount: '42.50',
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: '42.50',
          target: '42.50',
          needsSplit: true,
          planReason: 'greedy',
          minRecipientTrustPercent: 60,
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView initialVoucherId="voucher1" /></UiModeProvider>);

    await waitFor(() => {
      expect(screen.getByPlaceholderText('0.00')).toHaveValue(100);
      expect(screen.getByText(/100[.,]00/)).toBeInTheDocument();
    });

    const recipientInput = screen.getByTestId('recipient-search-input');
    fireEvent.change(recipientInput, {
      target: { value: 'humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=42.50&std=FreeTaler&note=Honey' },
    });

    await waitFor(() => {
      expect(recipientInput).toHaveValue('did:key:z6MkuRecipient99999999999999999999');
    });
    expect(screen.getByPlaceholderText('0.00')).toHaveValue(42.5);
    expect(screen.getByPlaceholderText(/note or reference/i)).toHaveValue('Honey');

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'prepare_transfer_plan',
        expect.objectContaining({
          recipientId: 'did:key:z6MkuRecipient99999999999999999999',
          targetAmount: '42.50',
        })
      );
      expect(screen.getByText(/42[.,]50/)).toBeInTheDocument();
    });
  });

  it('normalizes chat-embedded DID, humoco://contact, and humoco://card in recipient input', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');

    const chatDid = 'did:key:z6MkuT52y5aBqB9R5e6v18c8P4h5M8Z7v';
    fireEvent.change(recipientInput, {
      target: { value: `Hallo! Bitte an ${chatDid} senden.` },
    });
    expect(recipientInput).toHaveValue(chatDid);

    const contactDid = 'did:key:z6MkvContactUser11111111111111111';
    fireEvent.change(recipientInput, {
      target: { value: `Kontakt:\nhumoco://contact?did=${encodeURIComponent(contactDid)}&name=Bob` },
    });
    expect(recipientInput).toHaveValue(contactDid);

    const cardDid = 'did:key:z6MkwCardUser22222222222222222222';
    const cardWirePayload = Buffer.from(JSON.stringify({ did: cardDid }), 'utf8').toString('base64url');
    const cardB64 = Buffer.from(JSON.stringify({ card_wire: `header.${cardWirePayload}.sig` }), 'utf8')
      .toString('base64url');
    const prevImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'resolve_card_recipient') {
        return Promise.resolve({
          recipientId: cardDid,
          did: 'did:key:z6MkwCardUser22222222222222222222',
          displayName: 'Bob Shop',
        });
      }
      return prevImpl ? prevImpl(cmd, args) : Promise.resolve(undefined);
    });
    fireEvent.change(recipientInput, {
      target: { value: `humoco://card?env=${cardB64}` },
    });
    await waitFor(() => {
      expect(recipientInput).toHaveValue(cardDid);
    });
  });

  it('clears knownOffender trust alert immediately on recipient change before debounce settles', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    const offenderDid = 'did:key:z6MkuBadOffender1111111111111111';
    const cleanDid = 'did:key:z6MkuCleanUser222222222222222222';
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'check_reputation') {
        if (args?.offenderId === offenderDid) {
          return Promise.resolve({ knownOffender: 'proof-double-spend-1' });
        }
        return Promise.resolve('clean');
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');

    fireEvent.change(recipientInput, { target: { value: offenderDid } });

    await waitFor(() => {
      expect(screen.getByText(/Trust Alert|Vertrauenswarnung/i)).toBeInTheDocument();
    });

    fireEvent.change(recipientInput, { target: { value: cleanDid } });
    expect(screen.queryByText(/Trust Alert|Vertrauenswarnung/i)).not.toBeInTheDocument();
  });

  it('sendReducer resets privacyMode and privacyError when switching standard', () => {
    const startState = {
      ...initialSendState,
      selectedStandardId: 'std-a',
      selectedIsTest: false,
      privacyMode: 'stealth' as const,
      privacyError: true,
      targetAmountStr: '50',
    };

    const sameStd = sendReducer(startState, {
      type: 'SET_STANDARD',
      id: 'std-a',
      isTest: false,
      preserveAmount: true,
    });
    expect(sameStd.privacyMode).toBe('stealth');
    expect(sameStd.privacyError).toBe(false);
    expect(sameStd.targetAmountStr).toBe('50');

    const switchedStd = sendReducer(startState, {
      type: 'SET_STANDARD',
      id: 'std-b',
      isTest: true,
    });
    expect(switchedStd.selectedStandardId).toBe('std-b');
    expect(switchedStd.selectedIsTest).toBe(true);
    expect(switchedStd.privacyMode).toBeNull();
    expect(switchedStd.privacyError).toBe(false);
    expect(switchedStd.targetAmountStr).toBe('');
  });

  it('H5: locks Send while amount preview is pending after 10 -> 1 change and confirms exact snapshot', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '');
        const amt = target === '10' ? '10.00' : '1.00';
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5000,
              breakdown: {
                sBoomerang: 0,
                sEigen: 0,
                sAge: 0,
                sChain: 0,
                sFit: 0,
                sWot: 5000,
              },
              reason: 'greedy',
              amount: amt,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: amt,
          target,
          needsSplit: true,
          planReason: 'greedy',
          minRecipientTrustPercent: 100,
        });
      }
      if (cmd === 'create_transfer_bundle') {
        return Promise.resolve({
          bundleData: [1, 2, 3],
          bundleId: 'bundle-h5',
          involvedSourcesDetails: [],
          l2Dispatch: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z4567890123' } });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '10' } });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'prepare_transfer_plan',
        expect.objectContaining({ targetAmount: '10' }),
      );
      expect(screen.getByRole('button', { name: /Send Vouchers/i })).not.toBeDisabled();
    });

    fireEvent.change(amountInput, { target: { value: '1' } });
    // Immediately after editing amount (before debounce settles), Send MUST be disabled
    expect(screen.getByRole('button', { name: /Send Vouchers/i })).toBeDisabled();

    await waitFor(
      () => {
        expect(invoke).toHaveBeenCalledWith(
          'prepare_transfer_plan',
          expect.objectContaining({ targetAmount: '1' }),
        );
        expect(screen.getByRole('button', { name: /Send Vouchers/i })).not.toBeDisabled();
      },
      { timeout: 2500 },
    );

    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers/i }));
    const executeBtn = await screen.findByRole('button', { name: /Execute/i });
    fireEvent.click(executeBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'create_transfer_bundle',
        expect.objectContaining({
          sources: [expect.objectContaining({ localInstanceId: 'voucher1', amountToSend: '1.0000' })],
        }),
      );
    });
  });

  it('H6: discards stale resolve_card_recipient response when recipient is changed mid-flight', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    let resolveStaleCard!: (val: unknown) => void;
    const staleCardPromise = new Promise((resolve) => {
      resolveStaleCard = resolve;
    });

    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'resolve_card_recipient') {
        return staleCardPromise;
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    const cardPayloadB64 = Buffer.from(
      JSON.stringify({ card_wire: 'hdr.payload.sig' }),
      'utf8',
    ).toString('base64url');

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');

    fireEvent.change(recipientInput, {
      target: { value: `humoco://card?env=${cardPayloadB64}` },
    });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('resolve_card_recipient', expect.any(Object));
    });

    const newerDid = 'did:key:z6MkuManualOverride99999999999999';
    fireEvent.change(recipientInput, { target: { value: newerDid } });
    expect(recipientInput).toHaveValue(newerDid);

    resolveStaleCard({
      recipientId: 'did:key:z6MkuStaleCard0000000000000000000',
      did: 'did:key:z6MkuStaleCard0000000000000000000',
      displayName: 'Stale Card',
    });
    await Promise.resolve();
    await Promise.resolve();

    expect(recipientInput).toHaveValue(newerDid);
  });

  it('K6: clears selection and surfaces backend error without selectAmount fallback when prepare_transfer_plan fails', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        return Promise.reject(new Error('Plan selection blocked by backend guard'));
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z6MkuCleanUser222222222222222222' } });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '25' } });

    await waitFor(
      () => {
        expect(screen.getByText(/Plan selection blocked by backend guard/i)).toBeInTheDocument();
      },
      { timeout: 2500 },
    );

    expect(screen.queryByText(/1 Voucher Selected/i)).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Send Vouchers/i })).toBeDisabled();
  });

  it('caps targetAmountStr to available balance when typed amount exceeds balance', async () => {
    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);

    const amountInput = (await screen.findByPlaceholderText('0.00')) as HTMLInputElement;
    expect(amountInput.getAttribute('max')).toBe('100');

    fireEvent.change(amountInput, { target: { value: '250' } });

    expect(amountInput).toHaveValue(100);
    await waitFor(() => {
      expect(screen.getByText(/1 Voucher Selected/i)).toBeInTheDocument();
    });
  });

  it('ignores unitless amount in humoco://pay URI when no standard or unit is specified', async () => {
    render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByRole('textbox', { name: /User ID/i });

    const unitlessPayUri = 'humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=15&note=Spende';
    fireEvent.change(recipientInput, { target: { value: unitlessPayUri } });

    await waitFor(() => {
      expect(recipientInput).toHaveValue('did:key:z6MkuRecipient99999999999999999999');
    });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    expect(amountInput.value).toBe('');
    expect(screen.getByPlaceholderText(/note or reference/i)).toHaveValue('Spende');
  });

  it('keeps external humoco://pay request amount unclamped when it exceeds balance', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan' && String(args?.targetAmount ?? '') === '250') {
        return Promise.reject(new Error('Insufficient funds for requested 250 Taler'));
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');

    const overBalancePayUri = 'humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=250&unit=Taler&std=FreeTaler';
    fireEvent.change(recipientInput, { target: { value: overBalancePayUri } });

    const amountInput = await screen.findByPlaceholderText('0.00') as HTMLInputElement;
    await waitFor(() => {
      expect(amountInput).toHaveValue(250);
    });
    await waitFor(
      () => {
        expect(invoke).toHaveBeenCalledWith(
          'prepare_transfer_plan',
          expect.objectContaining({ targetAmount: '250' }),
        );
        expect(screen.getByText(/Insufficient funds for requested 250 Taler/i)).toBeInTheDocument();
      },
      { timeout: 2500 },
    );
    expect(amountInput).toHaveValue(250);
    expect(screen.getByRole('button', { name: /Send Vouchers/i })).toBeDisabled();
  });

  it('resolves known card display name for non-contact recipient in RecipientSelector and SendConfirmPanel', async () => {
    invalidateContactResolverCache();
    try {
      const cardOnlyDid = 'did:key:z6MkuCardOnly88888888888888888';
      const baseImpl = (invoke as Mock).getMockImplementation();
      (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_known_card_names') {
          return Promise.resolve([
            {
              did: cardOnlyDid,
              canonicalDid: cardOnlyDid,
              displayName: 'Bäckerei Korn',
              activeAdsCount: 1,
            },
          ]);
        }
        return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
      });

      render(<UiModeProvider initialMode="expert"><SendView /></UiModeProvider>);
      const recipientInput = await screen.findByTestId('recipient-search-input');
      fireEvent.change(recipientInput, { target: { value: cardOnlyDid } });

      expect(await screen.findByText('Bäckerei Korn')).toBeInTheDocument();

      const amountInput = document.getElementById('target-amount') as HTMLInputElement;
      fireEvent.change(amountInput, { target: { value: '10' } });

      await waitFor(() => {
        expect(screen.getByRole('button', { name: /Send Vouchers/i })).not.toBeDisabled();
      });
      fireEvent.click(screen.getByRole('button', { name: /Send Vouchers/i }));

      expect(await screen.findByRole('button', { name: /Execute/i })).toBeInTheDocument();
      expect(screen.getAllByText('Bäckerei Korn').length).toBeGreaterThanOrEqual(2);
    } finally {
      invalidateContactResolverCache();
    }
  });

  it('forwards &geo= from payment request URI into prepare_transfer_plan', async () => {
    render(
      <UiModeProvider initialMode="simple">
        <SendView initialPaymentUri="humoco://pay?to=did:key:z6MkuRecipient99999999999999999999&amount=10&unit=Taler&std=FreeTaler&geo=51.11%3A10.93%3A5%2C52.52%3A13.4%3A20" />
      </UiModeProvider>,
    );

    await waitFor(
      () => {
        expect(invoke).toHaveBeenCalledWith(
          'prepare_transfer_plan',
          expect.objectContaining({
            targetAmount: '10',
            recipientId: 'did:key:z6MkuRecipient99999999999999999999',
            recipientGeo: ['51.11:10.93:5', '52.52:13.4:20'],
          }),
        );
      },
      { timeout: 2500 },
    );
  });

  it('locks post-expiry courtesy redeem to original creator and full remaining amount before confirm modal', async () => {
    const expiredId = 'expired-v1';
    const creatorDid = 'did:key:z6MkuCreator11111111111111111111';
    const otherDid = 'did:key:z6MkuThirdParty2222222222222222';
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve([
          {
            ...mockVouchers[0],
            localInstanceId: expiredId,
            status: 'expired',
            currentAmount: '0',
            creatorId: creatorDid,
          },
        ]);
      }
      if (cmd === 'get_voucher_details') {
        return Promise.resolve({
          localInstanceId: expiredId,
          status: 'expired',
          currentAmount: '50',
          isExpired: true,
          expiredDays: 10,
          pastL2Retention: false,
          canCourtesyRedeem: true,
          displayCurrency: 'Taler',
          displayStandardName: 'FreeTaler',
          isTestVoucher: false,
          voucher: {
            voucherStandard: {
              name: 'FreeTaler',
              uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              standardDefinitionHash: 'h',
            },
            voucherId: 'vid-exp-1',
            voucherNonce: 'n-1',
            creationDate: '2024-01-01T00:00:00Z',
            validUntil: '2025-01-01T00:00:00Z',
            nonRedeemableTestVoucher: false,
            nominalValue: { amount: '50', unit: 'Taler' },
            creator: { id: creatorDid, firstName: 'Alice' },
            signatures: [],
            transactions: [{ tId: 't1', tType: 'transfer', tTime: '2024-02-01T00:00:00Z', recipientId: 'did:key:z789', amount: '50' }],
          },
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId={creatorDid} initialVoucherId={expiredId} />
      </UiModeProvider>,
    );

    expect(await screen.findByTestId('courtesy-redeem-banner')).toHaveTextContent(/10/);

    // 1. Changing recipient to third party must be rejected before confirmation modal
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: otherDid } });
    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i }));
    expect(
      await screen.findByText(/only be returned directly to its original creator|ausschließlich an den ursprünglichen Ersteller/i),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Execute|Ausführen/i })).not.toBeInTheDocument();

    // 2. Restore creator, open Expert manual amount & reduce amount -> rejected for partial split
    fireEvent.change(recipientInput, { target: { value: creatorDid } });
    const partialAmountInput = await screen.findByPlaceholderText('0.00');
    fireEvent.change(partialAmountInput, { target: { value: '25' } });
    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i }));
    expect(
      await screen.findByText(/only be redeemed in full without splitting|nur vollständig und ohne Teilung/i),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Execute|Ausführen/i })).not.toBeInTheDocument();
  });

  it('rejects unsupported future humoco://pay v=2 URIs with version error instead of falling back to DID', async () => {
    render(
      <UiModeProvider initialMode="expert">
        <SendView />
      </UiModeProvider>,
    );

    const recipientInput = (await screen.findByTestId('recipient-search-input')) as HTMLInputElement;
    const futurePayUri = 'humoco://pay?to=did%3Akey%3Az6MkuFutureRecipient1111111111111111&amount=10&v=2';
    fireEvent.change(recipientInput, { target: { value: futurePayUri } });

    expect(
      await screen.findByText(/humoco:\/\/pay.*version 2|Formatversion 2/i),
    ).toBeInTheDocument();
    expect(recipientInput.value).not.toBe('did:key:z6MkuFutureRecipient1111111111111111');
    expect(invoke).not.toHaveBeenCalledWith('check_reputation', expect.anything());
  });

  it('shows concrete split remainder and voluntary round-up chips only when split is needed', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '');
        if (target === '18.50') {
          return Promise.resolve({
            selected: [
              {
                localInstanceId: 'voucher1',
                score: 5000,
                breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 0 },
                reason: 'greedy',
                amount: '19.00',
                standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              },
            ],
            totalSelected: '19.00',
            target: '18.50',
            needsSplit: true,
            planReason: 'greedy',
            minRecipientTrustPercent: 85,
            roundUpOptions: [
              { amount: '19.00', delta: '0.50', voucherCount: 2 },
              { amount: '20.00', delta: '1.50', voucherCount: 1 },
            ],
          });
        }
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5000,
              breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 300 },
              reason: 'exactMatch',
              amount: target,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: target,
          target,
          needsSplit: false,
          planReason: 'exactMatch',
          minRecipientTrustPercent: 85,
          roundUpOptions: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z999999999999' } });

    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '18.50' } });

    expect(await screen.findByText(/0[.,]50 Taler automatically stay|0[.,]50 Taler automatisch als Wechselgeld/i)).toBeInTheDocument();
    expect(screen.getByTestId('round-up-options')).toBeInTheDocument();
    expect(screen.getByTestId('round-up-chip-exact')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('round-up-chip-19.00')).toHaveTextContent(/\+0[.,]50.*2/);
    expect(screen.getByTestId('round-up-chip-20.00')).toHaveTextContent(/\+1[.,]50.*1/);

    fireEvent.change(amountInput, { target: { value: '10' } });
    await waitFor(() => {
      expect(screen.queryByTestId('round-up-options')).not.toBeInTheDocument();
    });
  });

  it('switches immediately between round-up chips and exact, shows confirm hint, and clears anchor on manual edit or recipient change', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '');
        if (target === '18.50') {
          return Promise.resolve({
            selected: [
              {
                localInstanceId: 'voucher1',
                score: 5000,
                breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 0 },
                reason: 'greedy',
                amount: '19.00',
                standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              },
            ],
            totalSelected: '19.00',
            target: '18.50',
            needsSplit: true,
            planReason: 'greedy',
            minRecipientTrustPercent: 85,
            roundUpOptions: [
              { amount: '19.00', delta: '0.50', voucherCount: 2 },
              { amount: '20.00', delta: '1.50', voucherCount: 1 },
            ],
          });
        }
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5300,
              breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 300 },
              reason: 'exactMatch',
              amount: target,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: target,
          target,
          needsSplit: false,
          planReason: 'exactMatch',
          minRecipientTrustPercent: 85,
          roundUpOptions: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z999999999999' } });
    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '18.50' } });

    const chip20 = await screen.findByTestId('round-up-chip-20.00');
    fireEvent.click(chip20);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'prepare_transfer_plan',
        expect.objectContaining({ targetAmount: '20.00' }),
      );
      expect(screen.getByTestId('round-up-active-hint')).toBeInTheDocument();
    });
    expect(amountInput).toHaveValue(20);
    expect(screen.getByTestId('round-up-chip-20.00')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('round-up-chip-exact')).toBeInTheDocument();
    expect(screen.getByTestId('round-up-chip-19.00')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i }));
    expect(await screen.findByTestId('confirm-round-up-hint')).toHaveTextContent(/18[.,]50.*\+1[.,]50/);
    fireEvent.click(screen.getByRole('button', { name: /Cancel|Abbrechen/i }));

    fireEvent.click(screen.getByTestId('round-up-chip-exact'));
    await waitFor(() => {
      expect(screen.queryByTestId('round-up-active-hint')).not.toBeInTheDocument();
    });
    expect(amountInput).toHaveValue(18.5);

    fireEvent.click(await screen.findByTestId('round-up-chip-20.00'));
    await waitFor(() => {
      expect(screen.getByTestId('round-up-active-hint')).toBeInTheDocument();
    });

    // Manual typing clears anchor immediately
    fireEvent.change(amountInput, { target: { value: '15' } });
    expect(screen.queryByTestId('round-up-active-hint')).not.toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByTestId('round-up-options')).not.toBeInTheDocument();
    });

    // Re-anchor at 18.50 -> 20.00, then changing recipient clears anchor immediately
    fireEvent.change(amountInput, { target: { value: '18.50' } });
    fireEvent.click(await screen.findByTestId('round-up-chip-20.00'));
    await waitFor(() => {
      expect(screen.getByTestId('round-up-active-hint')).toBeInTheDocument();
    });
    fireEvent.change(recipientInput, { target: { value: 'did:key:z888888888888' } });
    expect(screen.queryByTestId('round-up-active-hint')).not.toBeInTheDocument();
    expect(screen.queryByTestId('round-up-options')).not.toBeInTheDocument();
  });

  it('keeps send enabled when re-clicking an already-active round-up chip and switches chip-to-chip without debounce', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '');
        if (target === '18.50') {
          return Promise.resolve({
            selected: [
              {
                localInstanceId: 'voucher1',
                score: 5000,
                breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 0 },
                reason: 'greedy',
                amount: '19.00',
                standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              },
            ],
            totalSelected: '19.00',
            target: '18.50',
            needsSplit: true,
            planReason: 'greedy',
            minRecipientTrustPercent: 85,
            roundUpOptions: [
              { amount: '19.00', delta: '0.50', voucherCount: 2 },
              { amount: '20.00', delta: '1.50', voucherCount: 1 },
            ],
          });
        }
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5300,
              breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 300 },
              reason: 'exactMatch',
              amount: target,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: target,
          target,
          needsSplit: false,
          planReason: 'exactMatch',
          minRecipientTrustPercent: 85,
          roundUpOptions: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z999999999999' } });
    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '18.50' } });

    const chip19 = await screen.findByTestId('round-up-chip-19.00');
    fireEvent.click(chip19);
    // Synchronous/immediate dispatch (no 400ms debounce) must already call prepare_transfer_plan for 19.00
    expect(invoke).toHaveBeenCalledWith(
      'prepare_transfer_plan',
      expect.objectContaining({ targetAmount: '19.00' }),
    );
    expect(await screen.findByTestId('round-up-active-hint')).toHaveTextContent(/\+0[.,]50/);

    // Direct chip-to-chip switch 19.00 -> 20.00 without returning to exact
    const chip20 = screen.getByTestId('round-up-chip-20.00');
    fireEvent.click(chip20);
    expect(invoke).toHaveBeenCalledWith(
      'prepare_transfer_plan',
      expect.objectContaining({ targetAmount: '20.00' }),
    );
    expect(await screen.findByTestId('round-up-active-hint')).toHaveTextContent(/\+1[.,]50/);

    const callsBeforeReclick = (invoke as Mock).mock.calls.filter(
      ([cmd]) => cmd === 'prepare_transfer_plan',
    ).length;

    // Re-clicking already-active 20.00 chip must be a no-op (must NOT deadlock Send button)
    fireEvent.click(screen.getByTestId('round-up-chip-20.00'));
    const callsAfterReclick = (invoke as Mock).mock.calls.filter(
      ([cmd]) => cmd === 'prepare_transfer_plan',
    ).length;
    expect(callsAfterReclick).toBe(callsBeforeReclick);

    const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
    expect(sendBtn).not.toBeDisabled();
    fireEvent.click(sendBtn);
    expect(await screen.findByTestId('confirm-round-up-hint')).toHaveTextContent(/18[.,]50.*\+1[.,]50/);
  });

  it('re-runs preview instead of deadlocking when target amount is clamped back to the same max value', async () => {
    render(<UiModeProvider initialMode="simple"><SendView /></UiModeProvider>);
    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'did:key:z999999999999' } });
    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '100' } });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'prepare_transfer_plan',
        expect.objectContaining({ targetAmount: '100' }),
      );
      expect(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i })).not.toBeDisabled();
    });

    const callsBefore = (invoke as Mock).mock.calls.filter(
      ([cmd]) => cmd === 'prepare_transfer_plan',
    ).length;

    fireEvent.change(amountInput, { target: { value: '1000' } });
    expect(amountInput.value).toBe('100');

    await waitFor(() => {
      const callsAfter = (invoke as Mock).mock.calls.filter(
        ([cmd]) => cmd === 'prepare_transfer_plan',
      ).length;
      expect(callsAfter).toBeGreaterThan(callsBefore);
      expect(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i })).not.toBeDisabled();
    });
  });

  it('keeps frozen roundUpSummary visible in confirmation modal even if live recipient context changes', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'prepare_transfer_plan') {
        const target = String(args?.targetAmount ?? '');
        if (target === '18.50') {
          return Promise.resolve({
            selected: [
              {
                localInstanceId: 'voucher1',
                score: 5000,
                breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 0 },
                reason: 'greedy',
                amount: '19.00',
                standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              },
            ],
            totalSelected: '19.00',
            target: '18.50',
            needsSplit: true,
            planReason: 'greedy',
            minRecipientTrustPercent: 85,
            roundUpOptions: [
              { amount: '20.00', delta: '1.50', voucherCount: 1 },
            ],
          });
        }
        return Promise.resolve({
          selected: [
            {
              localInstanceId: 'voucher1',
              score: 5300,
              breakdown: { sClosure: 0, sWot: 5000, sGeo: 0, sRouting: 5000, sEigen: 0, sAge: 0, sChain: 0, sFit: 300 },
              reason: 'exactMatch',
              amount: target,
              standardUuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
            },
          ],
          totalSelected: target,
          target,
          needsSplit: false,
          planReason: 'exactMatch',
          minRecipientTrustPercent: 85,
          roundUpOptions: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    const { rerender } = render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId="did:key:z999999999999" />
      </UiModeProvider>,
    );

    await screen.findByTestId('recipient-search-input');
    const amountInput = document.getElementById('target-amount') as HTMLInputElement;
    fireEvent.change(amountInput, { target: { value: '18.50' } });

    const chip20 = await screen.findByTestId('round-up-chip-20.00');
    fireEvent.click(chip20);
    expect(await screen.findByTestId('round-up-active-hint')).toHaveTextContent(/\+1[.,]50/);

    const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
    await waitFor(() => {
      expect(sendBtn).not.toBeDisabled();
    });
    fireEvent.click(sendBtn);
    expect(await screen.findByTestId('confirm-round-up-hint')).toHaveTextContent(/18[.,]50.*\+1[.,]50/);

    rerender(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId="did:key:z888888888888" />
      </UiModeProvider>,
    );

    await waitFor(() => {
      expect(screen.queryByTestId('round-up-active-hint')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('confirm-round-up-hint')).toHaveTextContent(/18[.,]50.*\+1[.,]50/);
  });

  it.each(['stale_local_backup', 'fork_detected'] as const)(
    'blocks sending in UI when walletSyncAlert is %s',
    async (alertKind) => {
      const baseImpl = (invoke as Mock).getMockImplementation();
      (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            ...mockConfig,
            uiPreferences: { ...mockConfig.uiPreferences, uiMode: 'simple' },
            lifecycle: {
              ...mockConfig.lifecycle,
              pendingRestoreL2Reconciliation: false,
              walletSyncAlert: {
                kind: alertKind,
                mirrorWriteUrl: 'https://sync.example/sync.php',
                localEpoch: 2,
                localTxNonce: 4,
                remoteEpoch: 3,
                remoteTxNonce: 5,
                detectedAt: '2026-11-28T00:00:00Z',
                hasSignedAckProof: false,
              },
            },
          });
        }
        return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
      });

      render(
        <UiModeProvider initialMode="simple">
          <SendView initialRecipientId="did:key:z999999999999" />
        </UiModeProvider>,
      );

      expect(
        await screen.findByText(
          alertKind === 'fork_detected'
            ? /Abweichender Synchronisationsstand erkannt|Conflicting sync state detected/i
            : /Veralteter Profilstand erkannt|Outdated local profile state detected/i,
        ),
      ).toBeInTheDocument();
      const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
      expect(sendBtn).toBeDisabled();
      const reconcileBtn = screen.queryByRole('button', {
        name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
      });
      expect(Boolean(reconcileBtn)).toBe(alertKind === 'stale_local_backup');
    },
  );

  it('renders friendly empty-balance actions instead of form hurdles when spendable balance is 0', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') return Promise.resolve([]);
      if (cmd === 'get_active_asset_classes') return Promise.resolve([]);
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView />
      </UiModeProvider>,
    );

    const emptyCard = await screen.findByTestId('send-empty-balance-card');
    expect(emptyCard).toBeInTheDocument();
    expect(screen.queryByTestId('recipient-search-input')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Create Voucher|Gutschein erstellen/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Receive|Empfangen/i })).toBeInTheDocument();
  });

  it('shows inline error in RecipientSelector when text is typed without selecting a valid recipient', async () => {
    render(
      <UiModeProvider initialMode="simple">
        <SendView />
      </UiModeProvider>,
    );

    const recipientInput = await screen.findByTestId('recipient-search-input');
    fireEvent.change(recipientInput, { target: { value: 'Alice Unselected' } });
    expect(screen.queryByTestId('recipient-selection-error')).not.toBeInTheDocument();

    const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
    fireEvent.click(sendBtn);

    const err = await screen.findByTestId('recipient-selection-error');
    expect(err).toHaveTextContent(/select a contact from the suggestions|wähle einen Kontakt aus den Vorschlägen/i);
  });

  it('SST-V4 Option B: unlocks manual selection & submit after auto-select skips KnownOffender-creator voucher', async () => {
    const cleanVoucher: VoucherSummary = {
      ...mockVouchers[0],
      localInstanceId: 'clean-20',
      currentAmount: '20.00',
    };
    const offenderSurvivorVoucher: VoucherSummary = {
      ...mockVouchers[0],
      localInstanceId: 'offender-active-50',
      creatorId: 'did:key:zEveOffender',
      currentAmount: '50.00',
      trust: {
        score: 0,
        trustPercent: 0,
        isOwnVoucher: false,
        blockedByOffender: true,
        additionalPathsCount: 0,
        viaGuarantor: false,
        bestPathNames: [],
      },
    };

    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve([cleanVoucher, offenderSurvivorVoucher]);
      }
      if (cmd === 'prepare_transfer_plan') {
        return Promise.reject(new Error('Insufficient funds. Needed: 50, Available: 20.00'));
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId="did:key:z456" />
      </UiModeProvider>,
    );

    const amountInput = await screen.findByLabelText(/Target Amount|Zielbetrag/i);
    fireEvent.change(amountInput, { target: { value: '50' } });

    expect(
      await screen.findByText(/automatically skipped|automatisch.*übersprungen/i),
    ).toBeInTheDocument();

    // Auto-select failure with 0 selected vouchers keeps Send disabled until user selects manually
    expect(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i })).toBeDisabled();

    fireEvent.click(screen.getByTestId('manual-voucher-selection-toggle'));
    const cardAmountEl = await screen.findByText(/50[.,]00/);
    const cardBtn = cardAmountEl.closest('[role="button"]') as HTMLElement;
    expect(cardBtn).not.toBeNull();
    fireEvent.keyDown(cardBtn, { key: 'Enter' });

    expect(await screen.findByTestId('offender-voucher-selected-warning')).toBeInTheDocument();
    expect(screen.queryByText(/automatically skipped|automatisch.*übersprungen/i)).not.toBeInTheDocument();
    const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
    expect(sendBtn).toBeEnabled();

    fireEvent.click(sendBtn);
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('evaluateWalletSyncAlert prioritizes fork_detected over pendingRestoreL2Reconciliation for needsL2Reconcile', () => {
    const tMock = ((k: string) => k) as unknown as Parameters<typeof evaluateWalletSyncAlert>[1];
    const forkSummary = evaluateWalletSyncAlert(
      {
        ...mockConfig.lifecycle,
        pendingRestoreL2Reconciliation: true,
        walletSyncAlert: {
          kind: 'fork_detected',
          mirrorWriteUrl: 'https://sync.example/sync.php',
          localEpoch: 2,
          localTxNonce: 4,
          remoteEpoch: 3,
          remoteTxNonce: 5,
          detectedAt: '2026-11-30T00:00:00Z',
          hasSignedAckProof: false,
        },
      },
      tMock,
    );
    expect(forkSummary.isForkDetected).toBe(true);
    expect(forkSummary.isSpendBlocked).toBe(true);
    expect(forkSummary.needsL2Reconcile).toBe(false);

    const pendingOnlySummary = evaluateWalletSyncAlert(
      {
        ...mockConfig.lifecycle,
        pendingRestoreL2Reconciliation: true,
        walletSyncAlert: null,
      },
      tMock,
    );
    expect(pendingOnlySummary.isForkDetected).toBe(false);
    expect(pendingOnlySummary.isSpendBlocked).toBe(true);
    expect(pendingOnlySummary.needsL2Reconcile).toBe(true);
  });

  it('handleReconcileL2 keeps block and shows error feedback while pendingRestoreL2Reconciliation stays true', async () => {
    let serverStillPending = true;
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_app_config') {
        return Promise.resolve({
          ...mockConfig,
          uiPreferences: { ...mockConfig.uiPreferences, uiMode: 'simple' },
          lifecycle: {
            ...mockConfig.lifecycle,
            pendingRestoreL2Reconciliation: serverStillPending,
            walletSyncAlert: null,
          },
        });
      }
      if (cmd === 'reconcile_restored_wallet_l2') {
        return Promise.resolve({
          activeVoucherQueriesCount: 0,
          reconciledSpentCount: 0,
          l2ReconciliationStatus: 'reconciled',
          pendingRestoreL2Reconciliation: serverStillPending,
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId="did:key:z456" />
      </UiModeProvider>,
    );

    const reconcileBtn = await screen.findByRole('button', {
      name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
    });
    const sendBtn = screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i });
    expect(sendBtn).toBeDisabled();

    // First attempt: backend keeps pendingRestoreL2Reconciliation = true
    fireEvent.click(reconcileBtn);
    expect(
      await screen.findByText(/Online-Sicherheitsabgleich ist noch nicht abgeschlossen|reconciliation is still incomplete/i),
    ).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Send Vouchers|Gutscheine senden/i })).toBeDisabled();

    // Positive control: backend clears pendingRestoreL2Reconciliation -> lock lifts
    serverStillPending = false;
    fireEvent.click(
      screen.getByRole('button', {
        name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
      }),
    );
    await waitFor(() => {
      expect(
        screen.queryByRole('button', {
          name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
        }),
      ).not.toBeInTheDocument();
    });
  });

  it('formats initial 0.00 summary amount via formatAmount so German locale displays 0,00', async () => {
    const originalToLocaleString = Number.prototype.toLocaleString;
    const spy = vi.spyOn(Number.prototype, 'toLocaleString').mockImplementation(function (
      this: number,
      _locales?: Intl.LocalesArgument,
      options?: Intl.NumberFormatOptions,
    ) {
      return new Intl.NumberFormat('de-DE', options).format(this);
    });
    try {
      render(
        <UiModeProvider initialMode="simple">
          <SendView />
        </UiModeProvider>,
      );
      expect(await screen.findByText('0,00')).toBeInTheDocument();
    } finally {
      spy.mockRestore();
      expect(Number.prototype.toLocaleString).toBe(originalToLocaleString);
    }
  });

  it('uses positive details.currentAmount over lastTx.amount for expired stealth split-change courtesy redeem', async () => {
    const expiredChangeId = 'expired-split-change-60';
    const creatorDid = 'did:key:z6MkuCreator11111111111111111111';
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve([
          {
            ...mockVouchers[0],
            localInstanceId: expiredChangeId,
            status: 'expired',
            currentAmount: '60',
            creatorId: creatorDid,
          },
        ]);
      }
      if (cmd === 'get_voucher_details') {
        return Promise.resolve({
          localInstanceId: expiredChangeId,
          status: 'expired',
          currentAmount: '60',
          isExpired: true,
          expiredDays: 5,
          pastL2Retention: false,
          canCourtesyRedeem: true,
          displayCurrency: 'Taler',
          displayStandardName: 'FreeTaler',
          isTestVoucher: false,
          voucher: {
            voucherStandard: {
              name: 'FreeTaler',
              uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              standardDefinitionHash: 'h',
            },
            voucherId: 'vid-exp-split-change',
            voucherNonce: 'n-split',
            creationDate: '2024-01-01T00:00:00Z',
            validUntil: '2025-01-01T00:00:00Z',
            nonRedeemableTestVoucher: false,
            nominalValue: { amount: '100', unit: 'Taler' },
            creator: { id: creatorDid, firstName: 'Alice' },
            signatures: [],
            transactions: [
              {
                tId: 't-split',
                tType: 'split',
                tTime: '2024-02-01T00:00:00Z',
                recipientId: 'did:key:zOther',
                amount: '40',
                senderRemainingAmount: '60',
              },
            ],
          },
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId={creatorDid} initialVoucherId={expiredChangeId} />
      </UiModeProvider>,
    );

    expect(await screen.findByTestId('courtesy-redeem-banner')).toBeInTheDocument();
    const amountInput = (await screen.findByPlaceholderText('0.00')) as HTMLInputElement;
    await waitFor(() => {
      expect(amountInput.value).toBe('60');
    });
  });

  it('does not offer courtesy redeem when details.currentAmount is 0', async () => {
    const redeemedId = 'expired-redeemed-0';
    const creatorDid = 'did:key:z6MkuCreator11111111111111111111';
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve([
          {
            ...mockVouchers[0],
            localInstanceId: redeemedId,
            status: 'expired',
            currentAmount: '0',
            creatorId: creatorDid,
          },
        ]);
      }
      if (cmd === 'get_voucher_details') {
        return Promise.resolve({
          localInstanceId: redeemedId,
          status: 'expired',
          currentAmount: '0',
          isExpired: true,
          expiredDays: 5,
          pastL2Retention: false,
          displayCurrency: 'Taler',
          displayStandardName: 'FreeTaler',
          isTestVoucher: false,
          voucher: {
            voucherStandard: {
              name: 'FreeTaler',
              uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              standardDefinitionHash: 'h',
            },
            voucherId: 'vid-exp-redeemed-0',
            voucherNonce: 'n-redeemed',
            creationDate: '2024-01-01T00:00:00Z',
            validUntil: '2025-01-01T00:00:00Z',
            nonRedeemableTestVoucher: false,
            nominalValue: { amount: '100', unit: 'Taler' },
            creator: { id: creatorDid, firstName: 'Alice' },
            signatures: [],
            transactions: [
              {
                tId: 't-xfer',
                tType: 'transfer',
                tTime: '2024-02-01T00:00:00Z',
                recipientId: creatorDid,
                amount: '100',
              },
            ],
          },
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId={creatorDid} initialVoucherId={redeemedId} />
      </UiModeProvider>,
    );

    await screen.findByTestId('recipient-search-input');
    expect(screen.queryByTestId('courtesy-redeem-banner')).not.toBeInTheDocument();
  });

  it('does not show courtesy redeem banner or inject voucher when expired >180d (canCourtesyRedeem=false)', async () => {
    const expiredId = 'expired-past-grace-v1';
    const creatorDid = 'did:key:z6MkuCreator11111111111111111111';
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_summaries') {
        return Promise.resolve([
          {
            ...mockVouchers[0],
            localInstanceId: expiredId,
            status: 'expired',
            currentAmount: '50',
            creatorId: creatorDid,
          },
        ]);
      }
      if (cmd === 'get_voucher_details') {
        return Promise.resolve({
          localInstanceId: expiredId,
          status: 'expired',
          currentAmount: '50',
          isExpired: true,
          expiredDays: 185,
          pastL2Retention: true,
          canCourtesyRedeem: false,
          displayCurrency: 'Taler',
          displayStandardName: 'FreeTaler',
          isTestVoucher: false,
          voucher: {
            voucherStandard: {
              name: 'FreeTaler',
              uuid: 'a1b2c3d4-e5f6-4789-8012-3456789abcde',
              standardDefinitionHash: 'h',
            },
            voucherId: 'vid-exp-past-grace-1',
            voucherNonce: 'n-past-grace',
            creationDate: '2024-01-01T00:00:00Z',
            validUntil: '2025-01-01T00:00:00Z',
            nonRedeemableTestVoucher: false,
            nominalValue: { amount: '100', unit: 'Taler' },
            creator: { id: creatorDid, firstName: 'Alice' },
            signatures: [],
            transactions: [],
          },
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SendView initialRecipientId={creatorDid} initialVoucherId={expiredId} />
      </UiModeProvider>,
    );

    await screen.findByTestId('recipient-search-input');
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('get_voucher_details', { localId: expiredId });
    });
    expect(screen.queryByTestId('courtesy-redeem-banner')).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith('prepare_transfer_plan', expect.anything());
  });

  it('disables confirmation modal Execute button while SendConfirmPanel isProcessing is true', () => {
    const recipientDid = 'did:key:z6MkuRecipient1111111111111111';
    render(
      <UiModeProvider initialMode="simple">
        <SendConfirmPanel
          recipientId={recipientDid}
          contacts={[]}
          selectedMap={new Map([['inst-1', '10']])}
          selectionStats={{ Minuto: { totalExact: '10', count: 1 } }}
          availableVouchers={[]}
          uuidToPrecisionMap={new Map()}
          privacyMode="public"
          isProcessing={true}
          isPreviewPending={false}
          showConfirm={true}
          confirmedSnapshot={{
            draftKey: 'draft-1',
            recipientId: recipientDid,
            selectedMap: new Map([['inst-1', '10']]),
            selectionStats: { Minuto: { totalExact: '10', count: 1 } },
            notes: '',
            sendProfileName: true,
            customSenderName: 'Alice',
            privacyMode: 'public',
            sendCardOverride: null,
            roundUpSummary: null,
          }}
          onPrepareTransfer={vi.fn()}
          onConfirmExecute={vi.fn()}
          onCancelConfirm={vi.fn()}
        />
      </UiModeProvider>,
    );

    const dialog = screen.getByRole('dialog');
    const confirmBtn = within(dialog).getByRole('button', { name: /Processing|Wird verarbeitet/i });
    expect(confirmBtn).toBeDisabled();
  });
});

