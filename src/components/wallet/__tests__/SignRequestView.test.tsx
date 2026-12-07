import { render, screen, waitFor, fireEvent, within } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { SignRequestView } from '../SignRequestView';
import { UiModeProvider } from '../../../context/UiModeContext';
import { invoke } from '@tauri-apps/api/core';
import { save } from '@tauri-apps/plugin-dialog';
import { writeFile } from '@tauri-apps/plugin-fs';
import { VoucherDetails, VoucherStandardInfo, AppConfigDto, SignatureImpact } from '../../../types';

// Mock the Tauri API
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  save: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
  writeFile: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('@tauri-apps/plugin-opener', () => ({
  revealItemInDir: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
  },
}));

vi.mock('../../../utils/settingsUtils', () => ({
  updateLastUsedDirectory: vi.fn().mockResolvedValue(undefined),
}));

const mockProtectAction = vi.fn((callback, _opts?: { requireFullAccess?: boolean }) => callback('test-password'));

vi.mock('../../../context/SessionContext', () => ({
  useSession: () => ({
    protectAction: mockProtectAction,
  }),
  useOptionalSession: () => null,
}));

vi.mock('../../../services/postService', () => ({
  postService: {
    replyDetachedSignatureViaPost: vi.fn(),
    dismissPendingPostItem: vi.fn().mockResolvedValue(undefined),
  },
}));

describe('SignRequestView Component (Minuto Standard)', () => {
  const confirmOpenModal = (buttonPattern: RegExp) => {
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByTestId('sign-confirm-modal-content')).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole('button', { name: buttonPattern }));
  };
  const mockVoucherDetails: VoucherDetails = {
    localInstanceId: 'voucher-123',
    status: 'active',
    voucher: {
      voucherStandard: {
        name: 'Minuto Standard',
        uuid: 'minuto-uuid-123',
        standardDefinitionHash: 'hash-123',
      },
      voucherId: 'voucher-id-123',
      voucherNonce: 'nonce-123',
      creationDate: '2024-01-01T00:00:00Z',
      validUntil: '2025-12-31T00:00:00Z',
      nonRedeemableTestVoucher: false,
      nominalValue: {
        unit: 'Minutos',
        amount: '100',
        abbreviation: 'MIN',
      },
      creator: {
        id: 'did:key:z123',
        firstName: 'John',
        lastName: 'Doe',
      },
      signatures: [],
      transactions: [],
    },
    displayCurrency: 'MIN',
    displayStandardName: 'Minuto Standard',
    isTestVoucher: false,
  };

  const mockStandards: VoucherStandardInfo[] = [
    {
      id: 'minuto_v1',
      displayName: 'Minuto Standard',
      content: `name = "Minuto Standard"
uuid = "minuto-uuid-123"`,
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

  const mockSignatureImpact: SignatureImpact = {
    isAllowedRole: true,
    maxSignaturesReached: false,
    alreadySigned: false,
    fatalConflicts: [],
    resolvedRules: ['Guarantor signature required'],
    gentleHints: [],
  };

  const mockOnBack = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve(mockStandards);
      }
      if (cmd === 'get_app_config') {
        return Promise.resolve(mockConfig);
      }
      if (cmd === 'get_profile') {
        return Promise.resolve({ id: 'did:key:signer', firstName: 'Alice' });
      }
      if (cmd === 'parse_standard_toml') {
        return Promise.resolve({
          immutable: {
            identity: {
              uuid: 'minuto-uuid-123',
              name: 'Minuto Standard',
              issuerId: '0:is@did:key:z6MkexampleIssuerDidKeyForTest1234567890',
            },
            blueprint: { unit: 'Minutos', abbreviation: 'MIN', collateralType: 'personal_guarantee' },
            features: { allowPartialTransfers: true, balancesAreSummable: true, testOnly: false, amountDecimalPlaces: 0, privacyMode: 'flexible', allowedTTypes: ['init', 'transfer', 'split'] },
            issuance: { validityDurationRange: ['P1Y', 'P10Y'], issuanceMinimumValidityDuration: 'P3Y', additionalSignaturesRange: [2, 2], allowedSignatureRoles: ['guarantor'], roundUpValidityTo: 'P1Y' },
            customRules: {},
          },
          mutable: {
            revision: 1,
            metadata: { issuerName: 'Human Money Project', keywords: [] },
            appConfig: { defaultValidityDuration: 'P5Y' },
            i18n: { en: { description: 'Minuto standard', ruleMessages: {} } },
          }
        });
      }
      if (cmd === 'evaluate_signature_suitability') {
        return Promise.resolve(mockSignatureImpact);
      }
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: false,
          passed: true,
          hasLayer2Anchor: false,
          sybilIndependentCount: 0,
          threshold: 0,
          serverCount: 0,
          untrustedServersCount: 0,
          servers: [],
          issues: [],
        });
      }
      if (cmd === 'create_detached_signature_response_bundle') {
        return Promise.resolve([1, 2, 3, 4]);
      }
      return Promise.resolve(undefined);
    });
  });

  it('renders voucher details for Minuto Standard', async () => {
    render(
      <SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />
    );

    await waitFor(() => {
      expect(screen.getByText(/Signature Request/i)).toBeInTheDocument();
      expect(screen.getByText(/Voucher Details/i)).toBeInTheDocument();
      expect(screen.getByText(/guarantor/i)).toBeInTheDocument();
    });
  });

  it('shows inline gender selection when gender is required, keeps it editable, and allows saving to profile', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_user_profile') return Promise.resolve({ id: 'did:key:signer', firstName: 'Alice' });
      if (cmd === 'get_my_market_profile') {
        return Promise.resolve({
          profile: { id: 'did:key:signer', firstName: 'Alice' },
          visibility: {
            name: 'everyone',
            organization: 'contacts',
            community: 'contacts',
            city: 'everyone',
            street: 'nobody',
            email: 'contacts',
            phone: 'contacts',
            url: 'everyone',
            picture: 'everyone',
            gender: 'contacts',
            coordinates: 'nobody',
          },
          skills: [],
          ads: [],
          maxHops: 2,
          validityYears: 2,
          allowInquiries: false,
          published: false,
          qrIsPartial: false,
        });
      }
      if (cmd === 'save_my_market_profile') return Promise.resolve(undefined);
      if (cmd === 'parse_standard_toml') {
        return Promise.resolve({
          immutable: {
            identity: { uuid: 'minuto-uuid-123', name: 'Minuto Standard', abbreviation: 'MIN' },
            issuance: { allowedSignatureRoles: ['guarantor'] },
            customRules: {
              genderRule: { expression: 'details.gender in ["1", "2"]' },
            },
          },
        });
      }
      if (cmd === 'evaluate_signature_suitability') return Promise.resolve(mockSignatureImpact);
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: false,
          passed: true,
          hasLayer2Anchor: false,
          retentionOk: null,
          sybilIndependentCount: 0,
          threshold: 0,
          serverCount: 0,
          untrustedServersCount: 0,
          servers: [],
          issues: [],
        });
      }
      return Promise.resolve(undefined);
    });

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const saveBtn = await screen.findByRole('button', { name: /Save to Profile & Verify/i });
    expect(screen.getByText(/Gender Specification Required in Profile/i)).toBeInTheDocument();
    expect(saveBtn).toBeDisabled();

    // Selecting '1' keeps the card mounted, enables Save, and still allows switching to '2'
    const select = screen.getByTestId('signer-gender-select') as HTMLSelectElement;
    fireEvent.change(select, { target: { value: '1' } });
    expect(select.value).toBe('1');
    expect(saveBtn).toBeEnabled();

    fireEvent.change(select, { target: { value: '2' } });
    expect(select.value).toBe('2');

    // Clicking Save persists the chosen gender via save_my_market_profile
    fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('save_my_market_profile', {
        request: expect.objectContaining({
          profile: expect.objectContaining({ gender: '2' }),
        }),
        password: 'test-password',
      });
    });
  });

  it('prefills compactly without leaking private street/phone and clears fields while preserving required gender', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_voucher_standards') return Promise.resolve(mockStandards);
      if (cmd === 'get_app_config') return Promise.resolve(mockConfig);
      if (cmd === 'get_user_profile') {
        return Promise.resolve({
          id: 'did:key:signer',
          firstName: 'Alice',
          lastName: 'Buerger',
          gender: '1',
          email: 'private@example.org',
          phone: '+49 170 9999999',
          address: {
            street: 'Geheimweg',
            houseNumber: '42',
            zipCode: '79098',
            city: 'Freiburg',
            country: 'DE',
          },
        });
      }
      if (cmd === 'parse_standard_toml') {
        return Promise.resolve({
          immutable: {
            identity: { uuid: 'minuto-uuid-123', name: 'Minuto Standard', abbreviation: 'MIN' },
            issuance: { allowedSignatureRoles: ['guarantor'] },
            customRules: {
              genderRule: { expression: 'details.gender in ["1", "2"]' },
            },
          },
        });
      }
      if (cmd === 'evaluate_signature_suitability') return Promise.resolve(mockSignatureImpact);
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: false,
          passed: true,
          hasLayer2Anchor: false,
          retentionOk: null,
          sybilIndependentCount: 0,
          threshold: 0,
          serverCount: 0,
          untrustedServersCount: 0,
          servers: [],
          issues: [],
        });
      }
      if (cmd === 'create_detached_signature_response_bundle') return Promise.resolve([1, 2, 3, 4]);
      return Promise.resolve(undefined);
    });
    (save as Mock).mockResolvedValue('/tmp/signature-selective.sig');

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    // Compact auto-fill shows Name + ZIP/City + required Gender, NEVER private street/phone/email
    await waitFor(() => {
      const summary = screen.getByTestId('signer-disclosure-summary');
      expect(summary).toHaveTextContent('Alice Buerger');
      expect(summary).toHaveTextContent('79098 Freiburg');
      expect(summary).not.toHaveTextContent('Geheimweg');
      expect(summary).not.toHaveTextContent('private@example.org');
      expect(summary).not.toHaveTextContent('+49 170 9999999');
    });

    // Clicking "Clear fields" removes name/city while retaining required gender and hiding the now-empty Clear button
    fireEvent.click(screen.getByTestId('signer-clear-details-btn'));
    await waitFor(() => {
      const updatedSummary = screen.getByTestId('signer-disclosure-summary');
      expect(updatedSummary).not.toHaveTextContent('Alice Buerger');
      expect(updatedSummary).not.toHaveTextContent('79098 Freiburg');
      expect(screen.queryByTestId('signer-clear-details-btn')).not.toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Sign Now/i }));
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('create_detached_signature_response_bundle', {
        voucher: mockVoucherDetails.voucher,
        role: 'guarantor',
        signerDetails: { gender: '1' },
        config: { type: 'TargetDid', value: ['did:key:z123', 'TrialDecryption'] },
        password: 'test-password',
        anchorManifestJson: null,
        anchorDelegationsJson: null,
        statement: null,
      });
    });
  });

  it('shows success screen after signing and saving signature file', async () => {
    (save as Mock).mockResolvedValue('/tmp/signature-voucher-.sig');

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });

    const signButton = screen.getByRole('button', { name: /Sign Now/i });
    fireEvent.click(signButton);
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('create_detached_signature_response_bundle', {
        voucher: mockVoucherDetails.voucher,
        role: 'guarantor',
        signerDetails: null,
        config: { type: 'TargetDid', value: ['did:key:z123', 'TrialDecryption'] },
        password: 'test-password',
        anchorManifestJson: null,
        anchorDelegationsJson: null,
        statement: null,
      });
      expect(writeFile).toHaveBeenCalledWith(
        '/tmp/signature-voucher-.sig',
        new Uint8Array([1, 2, 3, 4]),
      );
      expect(screen.getAllByText(/Signature \(\.sig\) Saved!/i).length).toBeGreaterThan(0);
      expect(screen.getByText('/tmp/signature-voucher-.sig')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Done/i })).toBeInTheDocument();
    });

    // Clicking Done calls onBack
    fireEvent.click(screen.getByRole('button', { name: /Done/i }));
    expect(mockOnBack).toHaveBeenCalledTimes(1);
  });

  it('replies via post when senderDid is provided and depositedTo > 0 (shows PostSent screen)', async () => {
    const { postService } = await import('../../../services/postService');
    const replyMock = vi.mocked(postService.replyDetachedSignatureViaPost).mockResolvedValue({
      msgId: 'msg-reply-123',
      depositedTo: 1,
      recipientDepositedTo: 1,
      errors: [],
    });

    render(
      <SignRequestView
        voucherData={mockVoucherDetails}
        senderDid="did:key:z6Mku7...alice"
        requestMsgId="msg-req-123"
        onBack={mockOnBack}
      />
    );

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });

    const signButton = screen.getByRole('button', { name: /Sign Now/i });
    fireEvent.click(signButton);
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      expect(mockProtectAction).toHaveBeenCalledWith(expect.any(Function), { requireFullAccess: true });
      expect(replyMock).toHaveBeenCalledWith(
        'msg-req-123',
        'did:key:z6Mku7...alice',
        expect.any(Array),
        'test-password'
      );
      expect(screen.getAllByText(/Signature Sent via (Post|sync service)/i).length).toBeGreaterThan(0);
      expect(screen.getByRole('button', { name: /Done/i })).toBeInTheDocument();
    });
  });

  it('falls back to .sig file save dialog when replyDetachedSignatureViaPost has depositedTo === 0 (§6.2 asymmetry rule)', async () => {
    const { postService } = await import('../../../services/postService');
    vi.mocked(postService.replyDetachedSignatureViaPost).mockResolvedValue({
      msgId: 'msg-reply-123',
      depositedTo: 0,
      recipientDepositedTo: 0,
      errors: ['No reachable sync endpoints'],
    });

    (save as Mock).mockResolvedValue('/tmp/signature-fallback.sig');

    render(
      <SignRequestView
        voucherData={mockVoucherDetails}
        senderDid="did:key:z6Mku7...alice"
        requestMsgId="msg-req-123"
        onBack={mockOnBack}
      />
    );

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });

    const signButton = screen.getByRole('button', { name: /Sign Now/i });
    fireEvent.click(signButton);
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      // Must fall back to file save and dismiss the pending request item
      expect(save).toHaveBeenCalled();
      expect(writeFile).toHaveBeenCalledWith(
        '/tmp/signature-fallback.sig',
        new Uint8Array([1, 2, 3, 4]),
      );
      expect(postService.dismissPendingPostItem).toHaveBeenCalledWith(
        'sign_request',
        'msg-req-123',
        'test-password',
      );
      expect(screen.getAllByText(/Signature \(\.sig\) Saved!/i).length).toBeGreaterThan(0);
      expect(screen.getByText('/tmp/signature-fallback.sig')).toBeInTheDocument();
    });
  });

  it('blocks guarantor signing when evaluate_guarantor_anchor_check fails', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: false,
          hasLayer2Anchor: true,
          retentionOk: false,
          sybilIndependentCount: 1,
          threshold: 2,
          serverCount: 3,
          untrustedServersCount: 0,
          servers: [],
          issues: ['sybil_independent_servers_below_threshold'],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    const { unmount } = render(
      <UiModeProvider initialMode="simple">
        <SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />
      </UiModeProvider>
    );

    const simpleCard = await screen.findByTestId('guarantor-anchor-check');
    expect(simpleCard).toHaveTextContent('Online protection requirements are incomplete for guarantor signing.');
    expect(simpleCard).not.toHaveTextContent(/Sybil|L2|Anchor|Quorum/i);
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
    unmount();

    // Expert mode shows detailed Sybil/Anchor/Retention counters
    render(
      <UiModeProvider initialMode="expert">
        <SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />
      </UiModeProvider>
    );
    const anchorCard = await screen.findByTestId('guarantor-anchor-check');
    expect(anchorCard).toHaveTextContent(/Sybil: 1\/2/);
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('disables trust-and-sign button when signature impact reports fatal conflicts', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_signature_suitability') {
        return Promise.resolve({
          isAllowedRole: true,
          fatalConflicts: ['Missing guarantor gender'],
          resolvedRules: [],
          gentleHints: [],
        });
      }
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 2,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 1,
          servers: [
            {
              lockPub: '11'.repeat(32),
              adminPub: 'aa'.repeat(32),
              writeUrl: 'https://s1.example/sync.php',
              trusted: false,
            },
          ],
          issues: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <UiModeProvider initialMode="simple">
        <SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />
      </UiModeProvider>
    );

    const trustBtn = await screen.findByRole('button', { name: /Trust these services & sign/i });
    expect(trustBtn).toBeDisabled();
    expect(screen.queryByText('https://s1.example/sync.php')).not.toBeInTheDocument();
  });

  it('offers 1-click trust-and-sign when anchor has untrusted protection services', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 2,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 1,
          servers: [
            {
              lockPub: '11'.repeat(32),
              adminPub: 'aa'.repeat(32),
              writeUrl: 'https://s1.example/sync.php',
              trusted: true,
            },
            {
              lockPub: '22'.repeat(32),
              adminPub: 'bb'.repeat(32),
              writeUrl: 'https://s2.example/sync.php',
              trusted: false,
            },
          ],
          issues: [],
        });
      }
      if (cmd === 'set_lock_server_trust') {
        return Promise.resolve({
          status: 'ready',
          readyTrustedCount: 2,
          servers: [],
          hasOfflineCachedAnchor: false,
          unresolvedIntentsCount: 0,
          pendingRestoreReconciliation: false,
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    (save as Mock).mockResolvedValue('/tmp/signature-trusted.sig');
    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const trustBtn = await screen.findByRole('button', { name: /Trust these services & sign/i });
    fireEvent.click(trustBtn);
    confirmOpenModal(/Trust these services & sign/i);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_lock_server_trust', {
        adminPub: 'bb'.repeat(32),
        trusted: true,
        password: 'test-password',
      });
      expect(invoke).toHaveBeenCalledWith('create_detached_signature_response_bundle', expect.anything());
    });
    expect(mockProtectAction).toHaveBeenCalledTimes(1);
  });

  it('blocks guarantor signing while anchor check is pending or when anchor check rejects', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return new Promise(() => {});
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    const { rerender } = render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    await screen.findByTestId('guarantor-anchor-check-loading');
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();

    // Now test technical failure path
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.reject(new Error('Anchor check offline error'));
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    rerender(
      <SignRequestView
        voucherData={{
          ...mockVoucherDetails,
          voucher: { ...mockVoucherDetails.voucher, voucherId: 'voucher-id-err' },
        }}
        onBack={mockOnBack}
      />
    );

    await screen.findByTestId('guarantor-anchor-check-error');
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('forwards anchorDelegationsJson to evaluate_guarantor_anchor_check and create_detached_signature_response_bundle (S06-F7)', async () => {
    const delegationsJson = JSON.stringify([{ lockPub: '11'.repeat(32), sig: 'aa'.repeat(64) }]);
    const manifestJson = JSON.stringify({ revision: 1, threshold: 2, servers: [] });
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 2,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 0,
          unverifiedDelegationsCount: 0,
          offenderCheckUnverified: false,
          servers: [],
          issues: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });
    (save as Mock).mockResolvedValue('/tmp/sig-delegations.sig');

    render(
      <SignRequestView
        voucherData={{
          ...mockVoucherDetails,
          anchorManifestJson: manifestJson,
          anchorDelegationsJson: delegationsJson,
        }}
        onBack={mockOnBack}
      />
    );

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'evaluate_guarantor_anchor_check',
        expect.objectContaining({
          manifestJson,
          anchorDelegationsJson: delegationsJson,
        })
      );
    });

    const signBtn = await screen.findByRole('button', { name: /Sign Now/i });
    fireEvent.click(signBtn);
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'create_detached_signature_response_bundle',
        expect.objectContaining({
          anchorManifestJson: manifestJson,
          anchorDelegationsJson: delegationsJson,
        })
      );
    });
  });

  it('disables Sign Now when signature impact reports disallowed role or fatal conflicts', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_signature_suitability') {
        return Promise.resolve({
          isAllowedRole: false,
          fatalConflicts: ['Creator cannot co-sign'],
          resolvedRules: [],
          gentleHints: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    expect(
      await screen.findByText('Standard Violation: The specified role is not authorized for this voucher.')
    ).toBeInTheDocument();
    expect(screen.getByText('Creator cannot co-sign')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('auto-discovers anchor manifest when voucher has layer2Anchor without inline manifest', async () => {
    const discoveredManifest = JSON.stringify({ revision: 1 });
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'discover_anchor_manifest_cmd') {
        return Promise.resolve({ manifestJson: discoveredManifest });
      }
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 1,
          threshold: 1,
          serverCount: 1,
          untrustedServersCount: 0,
          servers: [],
          issues: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <SignRequestView
        voucherData={{
          ...mockVoucherDetails,
          voucher: {
            ...mockVoucherDetails.voucher,
            layer2Anchor: 'aa'.repeat(32),
          },
        }}
        onBack={mockOnBack}
      />
    );

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'evaluate_guarantor_anchor_check',
        expect.objectContaining({
          manifestJson: discoveredManifest,
        })
      );
    });
  });

  it('blocks guarantor signing when standard is missing for an L2-anchored voucher', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve([]);
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(
      <SignRequestView
        voucherData={{
          ...mockVoucherDetails,
          voucher: {
            ...mockVoucherDetails.voucher,
            layer2Anchor: 'aa'.repeat(32),
          },
        }}
        onBack={mockOnBack}
      />
    );

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('get_voucher_standards');
    });
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('does not sign and renders translated error when set_lock_server_trust fails in trust-and-sign flow', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 2,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 1,
          servers: [
            {
              lockPub: '11'.repeat(32),
              adminPub: 'aa'.repeat(32),
              writeUrl: 'https://s1.example/sync.php',
              trusted: true,
            },
            {
              lockPub: '22'.repeat(32),
              adminPub: 'bb'.repeat(32),
              writeUrl: 'https://s2.example/sync.php',
              trusted: false,
            },
          ],
          issues: [],
        });
      }
      if (cmd === 'set_lock_server_trust') {
        return Promise.reject({
          code: 'error.auth.sessionTimeout',
          message: 'raw trust error',
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const trustBtn = await screen.findByRole('button', { name: /Trust these services & sign/i });
    fireEvent.click(trustBtn);
    confirmOpenModal(/Trust these services & sign/i);

    await waitFor(() => {
      expect(
        screen.getByText('Session timed out. Please provide your password.')
      ).toBeInTheDocument();
    });
    expect(screen.queryByText('raw trust error')).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith(
      'create_detached_signature_response_bundle',
      expect.anything()
    );
  });

  it('displays per-voucher requiredSignatures progress notice before signing', async () => {
    const voucherWithReq: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        signatures: [
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-g1',
            signerId: 'did:key:g1',
            signature: 'sig',
            signatureTime: '2024-01-02T00:00:00Z',
            role: 'guarantor',
          },
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-g2',
            signerId: 'did:key:g2',
            signature: 'sig',
            signatureTime: '2024-01-02T00:01:00Z',
            role: 'guarantor',
          },
        ],
        requiredSignatures: { guarantor: 5 },
      },
    };

    render(<SignRequestView voucherData={voucherWithReq} onBack={mockOnBack} />);

    const box = await screen.findByTestId('sign-request-required-signatures');
    expect(box).toHaveTextContent(/2\s*(of|von)\s*5/i);
  });

  it('omits requiredSignatures progress notice when requiredSignatures is absent or empty', async () => {
    const { unmount } = render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);
    await screen.findByText(/Signature Request/i);
    expect(screen.queryByTestId('sign-request-required-signatures')).not.toBeInTheDocument();
    unmount();

    const emptyReqVoucher: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        requiredSignatures: {},
      },
    };
    render(<SignRequestView voucherData={emptyReqVoucher} onBack={mockOnBack} />);
    await screen.findByText(/Signature Request/i);
    expect(screen.queryByTestId('sign-request-required-signatures')).not.toBeInTheDocument();
  });

  it('displays multi-role requiredSignatures progress before signing', async () => {
    const multiRoleVoucher: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        signatures: [
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-g1',
            signerId: 'did:key:g1',
            signature: 'sig',
            signatureTime: '2024-01-02T00:00:00Z',
            role: 'guarantor',
          },
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-n1',
            signerId: 'did:key:n1',
            signature: 'sig',
            signatureTime: '2024-01-02T00:01:00Z',
            role: 'notary',
          },
        ],
        requiredSignatures: { guarantor: 3, notary: 1 },
      },
    };

    render(<SignRequestView voucherData={multiRoleVoucher} onBack={mockOnBack} />);

    const box = await screen.findByTestId('sign-request-required-signatures');
    expect(box).toHaveTextContent(/1\s*\/\s*3/);
    expect(box).toHaveTextContent(/1\s*\/\s*1/);
  });

  it('shows liability badge distinction across guarantor vs witness and auto-preselects sole unfulfilled role', async () => {
    const multiRoleStandard: VoucherStandardInfo = {
      id: 'community_std',
      displayName: 'Community Standard',
      content: `name = "Community Standard"
uuid = "minuto-uuid-123"
[immutable.issuance]
allowed_signature_roles = ["guarantor", "witness"]
`,
    };
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve([multiRoleStandard]);
      }
      if (cmd === 'parse_standard_toml') {
        return Promise.resolve({
          immutable: {
            identity: { uuid: 'minuto-uuid-123', name: 'Community Standard' },
            issuance: { allowedSignatureRoles: ['guarantor', 'witness'] },
            customRules: {},
          },
          mutable: {},
        });
      }
      if (baseImpl) return baseImpl(cmd, args);
      return Promise.resolve(undefined);
    });

    const voucherWithFulfilledGuarantor: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        requiredSignatures: { guarantor: 1, witness: 1 },
        signatures: [
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-g1',
            signerId: 'did:key:zOtherGuarantor',
            signature: 'sig',
            signatureTime: '2024-01-02T00:00:00Z',
            role: 'guarantor',
          },
        ],
      },
    };

    render(<SignRequestView voucherData={voucherWithFulfilledGuarantor} onBack={mockOnBack} />);

    // Sole unfulfilled role ('witness') auto-selected, showing non-liability badge
    const roleBanner = await screen.findByTestId('role-meta-banner');
    expect(roleBanner).toHaveTextContent(/No financial liability|Keine finanzielle Haftung/i);

    // Switching role to guarantor flips badge explicitly to financial liability
    const roleSelect = screen.getByRole('combobox');
    fireEvent.change(roleSelect, { target: { value: 'guarantor' } });
    expect(screen.getByTestId('role-meta-banner')).toHaveTextContent(
      /Carries financial liability|Mit finanzieller Haftung/i,
    );
  });

  it('shows warning banner when own identity already signed', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_user_id') {
        return Promise.resolve('did:key:zSelfSigner');
      }
      if (baseImpl) return baseImpl(cmd, args);
      return Promise.resolve(undefined);
    });

    const alreadySignedVoucher: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        signatures: [
          {
            voucherId: 'voucher-id-123',
            signatureId: 'sig-self-g',
            signerId: 'did:key:zSelfSigner',
            signature: 'sig',
            signatureTime: '2024-01-02T00:00:00Z',
            role: 'guarantor',
          },
        ],
      },
    };

    render(<SignRequestView voucherData={alreadySignedVoucher} onBack={mockOnBack} />);

    const notice = await screen.findByTestId('already-signed-notice');
    expect(notice).toHaveTextContent(/one signature per identity|pro Identität ist nur eine Signatur/i);
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('disables sign button and warns when maximum additional signatures are already reached', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_signature_suitability') {
        return Promise.resolve({
          ...mockSignatureImpact,
          maxSignaturesReached: true,
        });
      }
      if (baseImpl) return baseImpl(cmd, args);
      return Promise.resolve(undefined);
    });

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const notice = await screen.findByTestId('max-signatures-reached-notice');
    expect(notice).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('trims optional statement before invoking detached signing and enforces 256 UTF-8 byte input limit', async () => {
    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    await screen.findByTestId('role-meta-banner');
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });
    const statementInput = screen.getByTestId('signature-statement-input') as HTMLInputElement;

    // Attempting to enter >256 UTF-8 bytes (e.g. 130x 'ü' = 260 bytes, though <200 chars) is blocked
    fireEvent.change(statementInput, { target: { value: 'ü'.repeat(130) } });
    expect(statementInput.value).toBe('');

    fireEvent.change(statementInput, { target: { value: '  Verified in town hall  ' } });
    expect(statementInput.value).toBe('  Verified in town hall  ');

    fireEvent.click(screen.getByRole('button', { name: /Sign Now/i }));
    confirmOpenModal(/Sign Now/i);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'create_detached_signature_response_bundle',
        expect.objectContaining({
          role: 'guarantor',
          statement: 'Verified in town hall',
        }),
      );
    });
  });

  it('shows local .sig path on desktop with a single saved title, while hiding raw Android content:// URIs', async () => {
    // 1. Desktop local filesystem path
    (save as Mock).mockResolvedValueOnce('/tmp/exports/signature-voucher-.sig');
    const firstRender = render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Sign Now/i }));
    confirmOpenModal(/Sign Now/i);

    expect(await screen.findByText('/tmp/exports/signature-voucher-.sig')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Show in File Manager|Reveal in Folder|Im Dateimanager zeigen/i })).toBeInTheDocument();
    expect(screen.getAllByText(/Signature \(\.sig\) Saved!|Unterschrift \(\.sig\) gespeichert!/i)).toHaveLength(1);
    firstRender.unmount();

    // 2. Android SAF content:// URI must not leak into Simple Mode UI
    const androidUri = 'content://com.android.providers.downloads.documents/document/25';
    (save as Mock).mockResolvedValueOnce(androidUri);
    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeEnabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /Sign Now/i }));
    confirmOpenModal(/Sign Now/i);

    expect(await screen.findByRole('button', { name: /^Done$|^Fertig$/i })).toBeInTheDocument();
    expect(screen.queryByText(androidUri)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Show in File Manager|Reveal in Folder|Im Dateimanager zeigen/i })).not.toBeInTheDocument();
  });

  it('runs evaluate_guarantor_anchor_check and blocks signing for non-guarantor co-signer roles like notary', async () => {
    const notaryStandard: VoucherStandardInfo = {
      id: 'notary_std',
      displayName: 'Notary Standard',
      content: `name = "Notary Standard"
uuid = "minuto-uuid-123"
[immutable.issuance]
allowed_signature_roles = ["notary"]
`,
    };
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'get_voucher_standards') {
        return Promise.resolve([notaryStandard]);
      }
      if (cmd === 'parse_standard_toml') {
        return Promise.resolve({
          immutable: {
            identity: { uuid: 'minuto-uuid-123', name: 'Notary Standard' },
            issuance: { allowedSignatureRoles: ['notary'], additionalSignaturesRange: [1, 1] },
            customRules: {},
          },
          mutable: {},
        });
      }
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: false,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 1,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 0,
          servers: [],
          issues: ['creator_controls_quorum_majority'],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    const notaryVoucher: VoucherDetails = {
      ...mockVoucherDetails,
      voucher: {
        ...mockVoucherDetails.voucher,
        layer2Anchor: 'aa'.repeat(32),
      },
    };

    render(<SignRequestView voucherData={notaryVoucher} onBack={mockOnBack} />);

    const card = await screen.findByTestId('guarantor-anchor-check');
    expect(card).toBeInTheDocument();
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'evaluate_guarantor_anchor_check',
        expect.objectContaining({
          voucher: expect.objectContaining({ layer2Anchor: 'aa'.repeat(32) }),
        }),
      );
    });
    expect(screen.getByRole('button', { name: /Sign Now/i })).toBeDisabled();
  });

  it('requires SignConfirmModal confirmation before invoking protectAction or signing and cancels cleanly', async () => {
    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const signBtn = await screen.findByRole('button', { name: /Sign Now/i });
    await waitFor(() => expect(signBtn).toBeEnabled());

    fireEvent.click(signBtn);

    const dialog = screen.getByRole('dialog');
    const summary = within(dialog).getByTestId('sign-confirm-modal-content');
    expect(summary).toHaveTextContent(/Guarantor|Bürge/i);
    expect(summary).toHaveTextContent('John Doe');
    expect(summary).toHaveTextContent('100');
    expect(summary).toHaveTextContent('MIN');
    expect(within(dialog).getByTestId('sign-confirm-liability-callout')).toBeInTheDocument();

    // Neither auth prompt nor signing RPC has run while modal is open
    expect(mockProtectAction).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith(
      'create_detached_signature_response_bundle',
      expect.anything(),
    );

    // Cancelling closes the modal without signing
    fireEvent.click(within(dialog).getByRole('button', { name: /Abbrechen|Cancel/i }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(mockProtectAction).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith(
      'create_detached_signature_response_bundle',
      expect.anything(),
    );
  });

  it('closes SignConfirmModal BEFORE protectAction resolves in trust-and-sign mode and blocks rapid double triggers', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'evaluate_guarantor_anchor_check') {
        return Promise.resolve({
          required: true,
          passed: true,
          hasLayer2Anchor: true,
          retentionOk: true,
          sybilIndependentCount: 2,
          threshold: 2,
          serverCount: 2,
          untrustedServersCount: 1,
          servers: [
            {
              lockPub: '11'.repeat(32),
              adminPub: 'aa'.repeat(32),
              writeUrl: 'https://s1.example/sync.php',
              trusted: true,
            },
            {
              lockPub: '22'.repeat(32),
              adminPub: 'bb'.repeat(32),
              writeUrl: 'https://s2.example/sync.php',
              trusted: false,
            },
          ],
          issues: [],
        });
      }
      return baseImpl ? baseImpl(cmd, args) : Promise.resolve(undefined);
    });

    let resolveAuth!: (val: unknown) => void;
    mockProtectAction.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveAuth = resolve;
        }),
    );

    render(<SignRequestView voucherData={mockVoucherDetails} onBack={mockOnBack} />);

    const trustBtn = await screen.findByRole('button', { name: /Trust these services & sign/i });
    await waitFor(() => expect(trustBtn).toBeEnabled());

    fireEvent.click(trustBtn);
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByTestId('sign-confirm-trust-callout')).toBeInTheDocument();

    const confirmBtn = within(dialog).getByRole('button', { name: /Trust these services & sign/i });
    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);

    // Modal MUST close immediately before protectAction resolves, and only one protectAction runs
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(mockProtectAction).toHaveBeenCalledTimes(1);

    // Cancelling authentication (returning null) leaves signing uncalled and screen usable
    resolveAuth(null);
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Sign Now/i })).toBeInTheDocument();
    });
    expect(invoke).not.toHaveBeenCalledWith(
      'create_detached_signature_response_bundle',
      expect.anything(),
    );
  });
});
