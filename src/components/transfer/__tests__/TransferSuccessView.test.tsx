import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { TransferSuccessView } from '../TransferSuccessView';
import { postService } from '../../../services/postService';
import { invoke } from '@tauri-apps/api/core';
import { save } from '@tauri-apps/plugin-dialog';
import { writeFile } from '@tauri-apps/plugin-fs';
import { revealItemInDir } from '@tauri-apps/plugin-opener';
import { UiModeProvider } from '../../../context/UiModeContext';
import type { AppConfigDto } from '../../../types';

// Mock dependencies
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  save: vi.fn().mockResolvedValue('/tmp/test.transfer'),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
  writeFile: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('@tauri-apps/plugin-opener', () => ({
  revealItemInDir: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../services/settingsService', () => ({
  settingsService: {
    getConfig: vi.fn().mockResolvedValue({
      uiPreferences: {
        uiMode: 'simple',
        lastUsedDirectory: '/tmp',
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
        publicSyncs: [
          {
            writeUrl: 'https://sync.example',
            readUrl: 'https://sync.example',
            dropPub: 'drop-pub-1',
            accessPubkey: 'acc-pub-1',
            enabled: true,
            authorizedChannels: ['post'],
          },
        ],
      },
      lifecycle: {
        pendingRestoreL2Reconciliation: false,
        backupDirty: false,
        lastBackupAt: null,
        lastSyncBackupAt: null,
      },
    } satisfies AppConfigDto),
  },
}));

vi.mock('../../../context/SessionContext', () => ({
  useSession: () => ({
    protectAction: vi.fn(async (cb) => cb('dummy-password')),
  }),
  useOptionalSession: () => null,
}));

vi.mock('../../../services/postService', () => ({
  postService: {
    depositTransferToPost: vi.fn(),
  },
}));

describe('TransferSuccessView Component (Dual-Delivery & SST-V4 Retry)', () => {
  const dummyBundleData = [1, 2, 3, 4, 5];
  const recipientId = 'did:key:z6Mku7...alice';
  const bundleId = 'bundle-xyz-42';

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_contacts') return [];
      return undefined;
    });
  });

  it('renders emerald success card when initially deposited to 1 or more sync endpoints', async () => {
    render(
      <UiModeProvider initialMode="expert">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={2}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    // Emerald card is visible
    expect(screen.getByText(/Payment deposited in Post/i)).toBeInTheDocument();
    expect(screen.getByText(/transfer bundle was securely deposited into 2 (Post sync|sync service)/i)).toBeInTheDocument();

    // Direct sharing options remain fully accessible (100% offline sovereignty)
    expect(screen.getByRole('button', { name: /save/i })).toBeInTheDocument();
  });

  it('renders amber pending card when initially deposited to 0 sync endpoints', async () => {
    render(
      <TransferSuccessView
        bundleData={dummyBundleData}
        recipientId={recipientId}
        summary="10.00 Minuto"
        bundleId={bundleId}
        initialDepositedTo={0}
        depositError="No active sync endpoints"
        onDone={vi.fn()}
      />
    );

    // Amber pending card is displayed
    expect(screen.getByText(/Deposit Pending or Incomplete/i)).toBeInTheDocument();
    expect(screen.getByText("No active sync endpoints")).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Redeposit into Post/i })).toBeInTheDocument();
  });

  it('CRITICAL SST-V4 RETRY INVARIANT: clicking retry calls depositTransferToPost and NEVER create_transfer_bundle', async () => {
    const depositMock = vi.mocked(postService.depositTransferToPost).mockResolvedValue({
      msgId: 'msg-deposit-123',
      depositedTo: 1,
      recipientDepositedTo: 1,
      errors: [],
    });

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    const retryBtn = screen.getByRole('button', { name: /Redeposit into Post/i });
    fireEvent.click(retryBtn);

    await waitFor(() => {
      // Must call postService.depositTransferToPost with exact bundleId
      expect(depositMock).toHaveBeenCalledWith(bundleId, 'dummy-password');
      // Must NEVER invoke create_transfer_bundle
      const invokeMock = vi.mocked(invoke);
      const createBundleCalls = invokeMock.mock.calls.filter(
        ([cmd]) => cmd === 'create_transfer_bundle'
      );
      expect(createBundleCalls).toHaveLength(0);
    });

    // Successfully transitioned to deposited status
    await waitFor(() => {
      expect(screen.getByTestId('post-deposit-success-card')).toBeInTheDocument();
      expect(screen.getAllByText(/Payment deposited in Post/i).length).toBeGreaterThanOrEqual(1);
    });
  });

  it('APP-UX-09 P3 Simple Mode: shows clear delivered-to heading without raw did:key and collapses direct handover buttons', async () => {
    const { container } = render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={2}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    await waitFor(() => {
      expect(screen.getByTestId('delivered-to-heading')).toBeInTheDocument();
    });

    expect(screen.getByTestId('delivered-to-heading').textContent).toContain('✓');
    expect(screen.getByTestId('delivered-to-heading').textContent).toMatch(/Delivered to/i);
    expect(container.innerHTML).not.toContain('did:key:');

    const handoverToggle = screen.getByTestId('direct-handover-toggle');
    expect(handoverToggle).toBeInTheDocument();
    expect(screen.queryByTestId('save-transfer-file-button')).not.toBeInTheDocument();

    fireEvent.click(handoverToggle);
    expect(screen.getByTestId('save-transfer-file-button')).toBeInTheDocument();
  });

  it('saves transfer bundle bytes via file dialog, skips writeFile on cancel, and calls onDone after save', async () => {
    const onDone = vi.fn();
    render(
      <UiModeProvider initialMode="expert">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          onDone={onDone}
        />
      </UiModeProvider>
    );

    vi.mocked(save).mockResolvedValueOnce(null);
    fireEvent.click(screen.getByTestId('save-transfer-file-button'));
    await waitFor(() => {
      expect(save).toHaveBeenCalledTimes(1);
    });
    expect(writeFile).not.toHaveBeenCalled();

    vi.mocked(save).mockResolvedValueOnce('/tmp/exported.transfer');
    fireEvent.click(screen.getByTestId('save-transfer-file-button'));
    await waitFor(() => {
      expect(writeFile).toHaveBeenCalledWith(
        '/tmp/exported.transfer',
        new Uint8Array(dummyBundleData),
      );
    });

    fireEvent.click(screen.getByRole('button', { name: /Finish & Back to Overview|Abschließen & zurück zur Übersicht/i }));
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('surfaces error and stays in pending state when redeposit fails', async () => {
    vi.mocked(postService.depositTransferToPost).mockRejectedValueOnce(new Error('sync offline'));

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    fireEvent.click(screen.getByTestId('retry-deposit-button'));

    await waitFor(() => {
      expect(screen.getByText(/sync offline/i)).toBeInTheDocument();
    });
    expect(screen.queryByTestId('post-deposit-success-card')).not.toBeInTheDocument();
    expect(screen.getByTestId('post-deposit-retry-card')).toBeInTheDocument();
  });

  it('uses recipientDeliveredTo (not own mirror copies) for sync count and shows delivered hero + optional file copy', () => {
    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={2}
          initialRecipientDepositedTo={1}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    expect(screen.getByTestId('transfer-hero-subtitle').textContent).toMatch(/encrypted and deposited in the recipient/i);
    expect(screen.getByText(/deposited into 1 sync service/i)).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('direct-handover-toggle'));
    expect(screen.getByText(/Optional File Handover/i)).toBeInTheDocument();
    expect(screen.getByText(/already waiting in the sync service/i)).toBeInTheDocument();
  });

  it('distinguishes own backup copy only from complete offline handover and does not claim profile sync on file save', async () => {
    const { container, unmount } = render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={1}
          initialRecipientDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    expect(screen.getByTestId('transfer-hero-subtitle').textContent).toMatch(/own backup copy/i);
    expect(screen.getByText(/Saved as Own Backup Copy Only/i)).toBeInTheDocument();
    expect(container.textContent).not.toContain('did:key:');

    unmount();

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          initialRecipientDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    expect(screen.getByTestId('transfer-hero-subtitle').textContent).toMatch(/hand it over directly to the recipient/i);
    vi.mocked(save).mockResolvedValueOnce('/tmp/offline.transfer');
    fireEvent.click(screen.getByTestId('save-transfer-file-button'));

    await waitFor(() => {
      expect(screen.getByText(/Payment file saved locally/i)).toBeInTheDocument();
    });
    expect(screen.queryByText(/Profile synchronized/i)).not.toBeInTheDocument();
  });

  it('hides reveal-in-folder button for Android content:// URIs while rendering and invoking it for local paths', async () => {
    const contentUri = 'content://com.android.externalstorage.documents/document/77';
    vi.mocked(save).mockResolvedValueOnce(contentUri);

    const { unmount } = render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          initialRecipientDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    fireEvent.click(screen.getByTestId('save-transfer-file-button'));
    await screen.findByText(/Payment file saved locally/i);
    expect(writeFile).toHaveBeenCalledWith(contentUri, new Uint8Array(dummyBundleData));
    expect(screen.queryByRole('button', { name: /Show in File Manager|Im Dateimanager zeigen/i })).not.toBeInTheDocument();

    unmount();
    vi.clearAllMocks();
    vi.mocked(save).mockResolvedValueOnce('/tmp/local.transfer');

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          initialRecipientDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    fireEvent.click(screen.getByTestId('save-transfer-file-button'));
    const revealBtn = await screen.findByRole('button', { name: /Show in File Manager|Im Dateimanager zeigen/i });
    fireEvent.click(revealBtn);
    expect(revealItemInDir).toHaveBeenCalledWith('/tmp/local.transfer');
  });

  it('P1: translates backend deposit error codes returned in res.errors instead of showing raw keys', async () => {
    vi.mocked(postService.depositTransferToPost).mockResolvedValueOnce({
      depositedTo: 0,
      recipientDepositedTo: 0,
      msgId: 'msg-err-1',
      deferredCount: 0,
      queuedForNextFlush: false,
      errors: ['error.sync.unreachable'],
    });

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    fireEvent.click(screen.getByTestId('retry-deposit-button'));

    await waitFor(() => {
      expect(screen.getByText('Sync service is currently unreachable.')).toBeInTheDocument();
    });
    expect(screen.queryByText('error.sync.unreachable')).not.toBeInTheDocument();
  });

  it('shows translated partial deposit warning inside post-deposit-success-card when recipient delivery succeeded alongside partial errors', () => {
    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId={recipientId}
          summary="10.00 Minuto"
          bundleId={bundleId}
          initialDepositedTo={1}
          initialRecipientDepositedTo={1}
          depositError="Payload exceeds the sync server's size limit."
          onDone={vi.fn()}
        />
      </UiModeProvider>
    );

    const card = screen.getByTestId('post-deposit-success-card');
    expect(card).toHaveTextContent("Note: Delivery failed for some destinations (Payload exceeds the sync server's size limit.).");
  });

  it('displays saved contact name cleanly rather than Unknown person once resolved', async () => {
    const contactService = (await import('../../../services/contactService')).contactService;
    const contactsSpy = vi.spyOn(contactService, 'getContacts').mockResolvedValueOnce([
      {
        did: recipientId,
        profile: {
          id: recipientId,
          firstName: 'Dave',
          lastName: 'Builder',
        },
        tags: [],
        addedAt: '2026-01-01T00:00:00.000Z',
      },
    ]);
    try {
      render(
        <UiModeProvider initialMode="simple">
          <TransferSuccessView
            bundleData={dummyBundleData}
            recipientId={recipientId}
            summary="10.00 Minuto"
            bundleId={bundleId}
            initialDepositedTo={1}
            initialRecipientDepositedTo={1}
            onDone={vi.fn()}
          />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByTestId('delivered-to-heading')).toHaveTextContent(/Dave Builder/);
      });
      expect(screen.queryByText(/Unbekannte Person|Unknown person/i)).not.toBeInTheDocument();
    } finally {
      contactsSpy.mockRestore();
    }
  });

  it('hides amber pending-deposit banner in pure offline mode when neither local nor recipient sync endpoints exist', async () => {
    const { settingsService } = await import('../../../services/settingsService');
    const baseCfg = await settingsService.getConfig();
    vi.mocked(settingsService.getConfig).mockResolvedValueOnce({
      ...baseCfg,
      securityPolicy: {
        ...baseCfg.securityPolicy,
        marketSelectedSyncs: [],
        publicSyncs: [],
      },
    });

    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId="did:key:z6MkhcEpgnpa5qQZz8gzdy84xH24RW7GZorVLtGd1614gvG1"
          summary="15.50 TEST-Taler"
          bundleId="bundle-offline-999"
          initialDepositedTo={0}
          initialRecipientDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    await waitFor(() => {
      expect(screen.queryByTestId('post-deposit-retry-card')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('save-transfer-file-button')).toBeInTheDocument();
  });

  it('includes seconds and short bundle suffix in saved .transfer filename to prevent Android SAF collisions', async () => {
    render(
      <UiModeProvider initialMode="simple">
        <TransferSuccessView
          bundleData={dummyBundleData}
          recipientId="did:key:z6MkhcEpgnpa5qQZz8gzdy84xH24RW7GZorVLtGd1614gvG1"
          summary="15.50 TEST-Taler"
          bundleId="ab12cd34ef56"
          initialDepositedTo={0}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    fireEvent.click(screen.getByTestId('save-transfer-file-button'));

    await waitFor(() => {
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({
          defaultPath: expect.stringMatching(/^z6MkhcEp_\d{8}_\d{6}_ab12cd\.transfer$/),
        }),
      );
    });
  });
});
