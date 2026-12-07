import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, vi, Mock } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { ReceiveSuccessView } from '../ReceiveSuccessView';
import { ReceiveSuccessPayload, L2QuorumInfo } from '../../../types';
import { UiModeProvider } from '../../../context/UiModeContext';

vi.mock('../../../utils/log', () => ({ logger: { info: vi.fn(), error: vi.fn() } }));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

const payload: ReceiveSuccessPayload = {
  senderId: '', transferSummary: { summableAmounts: { EUR: '10' }, countableItems: {} },
  involvedVouchers: ['received-voucher'],
};

describe('ReceiveSuccessView payment evidence', () => {
  it.each([undefined, { status: 'final', signerCount: 15, activeNodesCount: 20, shardId: 1 }])(
    'does not confirm payment from bundle import or a claimed quorum', (l2Quorum) => {
      render(
        <UiModeProvider initialMode="expert">
          <ReceiveSuccessView payload={{ ...payload, l2Quorum: l2Quorum as L2QuorumInfo | undefined }} onDone={vi.fn()} />
        </UiModeProvider>
      );
      expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Unverified|Ungeprüft/i);
      expect(screen.queryByTestId('l2-quorum-count')).not.toBeInTheDocument();
      fireEvent.click(screen.getByTestId('l2-toggle-details'));
      expect(screen.getByText(/Keine Verbindung zu einem Sync-Dienst|No sync service connection/)).toBeInTheDocument();
    },
  );

  it('renders 2-pillar security indicator in expert mode', () => {
    render(<UiModeProvider initialMode="expert"><ReceiveSuccessView payload={payload} onDone={vi.fn()} /></UiModeProvider>);
    expect(screen.getByTestId('two-pillar-security')).toBeInTheDocument();
    expect(screen.getByTestId('pillar-1-l1')).toHaveTextContent(/1\. Gutschein-Echtheit|1\. Voucher Authenticity/i);
    expect(screen.getByTestId('pillar-1-l1')).toHaveTextContent(/Echt & gültig|Authentic & valid/i);
    expect(screen.getByTestId('l2-quorum-badge')).toBeInTheDocument();
  });

  it('retains detected conflict warnings', () => {
    render(<UiModeProvider initialMode="expert"><ReceiveSuccessView payload={{ ...payload, verifiableConflicts: { conflict: [] } }} onDone={vi.fn()} /></UiModeProvider>);
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Conflict|Konflikt/i);
    expect(screen.getByTestId('pillar-1-l1')).toHaveTextContent(/Format intakt|Format intact/i);
  });

  it('releases goods automatically on verified Confirmed checkout verdict (Level 2 green)', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Confirmed',
              canReleaseGoodsAutomatically: true,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: true,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Confirmed|Bestätigt/i);
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent('●●');
    const goodsCard = screen.getByTestId('goods-release-card');
    expect(goodsCard).toHaveTextContent(/Ware sicher herausgeben|Safely hand over goods/i);
    expect(goodsCard).toHaveTextContent(/Verified online|Online bestätigt/i);
    expect(screen.queryByTestId('merchant-approve-btn')).not.toBeInTheDocument();
  });

  it('releases goods automatically on Provisional checkout (Level 1 green) without requiring a warning click', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Provisional',
              canReleaseGoodsAutomatically: true,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: true,
              merchantWarning: 'Provisional quorum registered',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Pending|Vorläufig/i);
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent('●○');
    const goodsCard = screen.getByTestId('goods-release-card');
    expect(goodsCard).toHaveTextContent(/Ware freigegeben|Goods released/i);
    expect(goodsCard).toHaveTextContent(/Provisionally checked|Vorläufig geprüft/i);
    expect(screen.queryByTestId('merchant-approve-btn')).not.toBeInTheDocument();
  });

  it('requires cashier acceptance on trust basis for offline/unverified checkout', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Found',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Keine Server-Verbindung vorhanden.',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Unverified|Ungeprüft/i);
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent('○○');
    const goodsCard = screen.getByTestId('goods-release-card');
    expect(goodsCard).toHaveTextContent(/Vertrauensbasis|Trust Basis/i);
    const approveBtn = screen.getByTestId('merchant-approve-btn');
    expect(approveBtn).toBeInTheDocument();

    // Click explicit merchant approval button
    fireEvent.click(approveBtn);
    expect(screen.getByTestId('merchant-approved-badge')).toBeInTheDocument();
    expect(screen.getByTestId('merchant-approved-badge')).toHaveTextContent(/Auf Vertrauensbasis angenommen|Accepted on trust basis/i);
  });

  it('blocks goods release on Quarantined double-spend collision', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Quarantined:Double spend detected',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Double-spend detected',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Conflict|Konflikt/i);
    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(/WARE NICHT HERAUSGEBEN|DO NOT HAND OVER GOODS|Ware keinesfalls herausgeben/i);
    expect(screen.queryByTestId('merchant-approve-btn')).not.toBeInTheDocument();
  });

  it('does not authorize automatic release or final status if outcome is Confirmed without live proof', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Confirmed',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Keine Server-Verbindung vorhanden.',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Unverified|Ungeprüft/i);
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent('○○');
    expect(screen.queryByTestId('l2-quorum-count')).not.toBeInTheDocument();
    expect(screen.getByTestId('merchant-approve-btn')).toBeInTheDocument();
  });

  it('renders OfflineOnly (N=0) and Yellow checkout verdicts requiring merchant trust approval', () => {
    const { rerender } = render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'OfflineOnly',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Voucher configured with N=0.',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Offline \(N=0\)|offline_only|Offline-Only/i);
    expect(screen.getByTestId('merchant-approve-btn')).toBeInTheDocument();

    rerender(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Yellow:Insufficient trusted receipts',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Insufficient trusted server receipts.',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );
    expect(screen.getByTestId('l2-status-pill')).toHaveTextContent(/Eingeschränkt|Restricted|yellow/i);
    expect(screen.getByTestId('merchant-approve-btn')).toBeInTheDocument();
  });

  it('gives isQuarantined red hero visual priority over isReplay when both flags are set', () => {
    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          verifiableConflicts: { conflict: [] },
          isReplay: true,
          checkoutVerdict: {
            outcome: 'Quarantined:DoubleSpend',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: false,
            isGoodsReleaseAuthorized: false,
          },
        }}
        onDone={vi.fn()}
      />,
    );

    expect(screen.getByRole('heading', { level: 1, name: /Sicherheitswarnung|Security Warning/i })).toBeInTheDocument();
    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(/WARE NICHT HERAUSGEBEN|DO NOT HAND OVER GOODS/i);
    expect(screen.queryByText(/Bereits verbucht|Already Processed/i)).not.toBeInTheDocument();
  });

  it('renders Yellow:MultiVoucherManualApproval warning and manual merchant approval control', () => {
    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          checkoutVerdict: {
            outcome: 'Yellow:MultiVoucherManualApproval',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: true,
            isGoodsReleaseAuthorized: false,
            merchantWarning: 'Multi-voucher bundle requires manual inspection.',
          },
        }}
        onDone={vi.fn()}
      />,
    );

    expect(screen.getByText(/mehrere Gutscheine|multiple vouchers/i)).toBeInTheDocument();
    expect(screen.getByTestId('merchant-approve-btn')).toBeInTheDocument();
  });

  it('keeps clean payments released while showing a separate non-blocking notice for unrelated open conflicts', () => {
    render(
      <UiModeProvider initialMode="expert">
        <ReceiveSuccessView
          payload={{
            ...payload,
            conflictSummaries: [],
            unrelatedOpenConflictsCount: 1,
            checkoutVerdict: {
              outcome: 'Confirmed',
              canReleaseGoodsAutomatically: true,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: true,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(/Ware sicher herausgeben|Safely hand over goods/i);
    expect(screen.getByTestId('unrelated-conflicts-notice')).toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1, name: /Sicherheitswarnung|Security Warning/i })).not.toBeInTheDocument();
  });

  it('F2: renders intuitive green online-verified checkmark badge on Confirmed checkout', () => {
    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          newlyCommitted: true,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'Confirmed',
            canReleaseGoodsAutomatically: true,
            requiresMerchantApproval: false,
            isGoodsReleaseAuthorized: true,
          },
        }}
        onDone={vi.fn()}
      />,
    );

    expect(screen.getByTestId('online-verified-badge')).toBeInTheDocument();
    expect(screen.getByTestId('online-verified-badge')).toHaveTextContent(
      /Online geprüft|Verified online/i,
    );
  });

  it('F2: does not render uncommitted OfflineOnly verdict as Replay and commits via forceTrustOffline on approve click', async () => {
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_voucher_summaries') return [];
      if (cmd === 'receive_bundle') {
        return {
          ...payload,
          newlyCommitted: true,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: false,
            isGoodsReleaseAuthorized: true,
          },
        };
      }
      return undefined;
    });

    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          purchaseId: 'bundle-abc123',
          newlyCommitted: false,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: true,
            isGoodsReleaseAuthorized: false,
          },
        }}
        pendingCommit={{
          bundleData: [9, 8, 7],
          standardDefinitionsToml: { 'std-1': 'toml' },
        }}
        onDone={vi.fn()}
      />,
    );

    expect(screen.queryByText(/Bereits verbucht|Already Processed/i)).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent(
      /Prüfung & Bestätigung|Review & confirmation/i,
    );

    fireEvent.click(screen.getByTestId('merchant-approve-btn'));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        'receive_bundle',
        expect.objectContaining({
          bundleData: [9, 8, 7],
          commitMode: 'forceTrustOffline',
          purchaseId: 'bundle-abc123',
          forceAcceptToleranceBundle: false,
        }),
      );
    });
    expect(await screen.findByTestId('merchant-approved-badge')).toBeInTheDocument();
  });

  it('H5: opens ToleranceConfirmationModal on pendingCommit bundleToleranceZone error and retries with forceAcceptToleranceBundle + purchaseId', async () => {
    let receiveCalls = 0;
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_voucher_summaries') return [];
      if (cmd === 'receive_bundle') {
        receiveCalls += 1;
        if (receiveCalls === 1) {
          throw {
            code: 'error.transfer.bundleToleranceZone',
            message: 'Time tolerance zone warning',
          };
        }
        return {
          ...payload,
          purchaseId: 'bundle-abc123',
          newlyCommitted: true,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: false,
            isGoodsReleaseAuthorized: true,
          },
        };
      }
      return undefined;
    });

    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          purchaseId: 'bundle-abc123',
          newlyCommitted: false,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: true,
            isGoodsReleaseAuthorized: false,
          },
        }}
        pendingCommit={{
          bundleData: [9, 8, 7],
          standardDefinitionsToml: { 'std-1': 'toml' },
        }}
        onDone={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId('merchant-approve-btn'));

    const dialog = await screen.findByRole('dialog');
    const checkbox = dialog.querySelector('input[type="checkbox"]') as HTMLInputElement;
    expect(checkbox).toBeInTheDocument();
    fireEvent.click(checkbox);

    const importBtn = screen.getByRole('button', { name: /Import Anyway/i });
    fireEvent.click(importBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenLastCalledWith(
        'receive_bundle',
        expect.objectContaining({
          bundleData: [9, 8, 7],
          commitMode: 'forceTrustOffline',
          purchaseId: 'bundle-abc123',
          forceAcceptToleranceBundle: true,
        }),
      );
    });
    expect(await screen.findByTestId('merchant-approved-badge')).toBeInTheDocument();
  });

  it('calls onDone when clicking Done and surfaces non-tolerance pendingCommit errors without marking approved', async () => {
    const onDone = vi.fn();
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_voucher_summaries') return [];
      if (cmd === 'receive_bundle') {
        throw new Error('storage write error');
      }
      return undefined;
    });

    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          purchaseId: 'bundle-err-1',
          newlyCommitted: false,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: true,
            isGoodsReleaseAuthorized: false,
          },
        }}
        pendingCommit={{
          bundleData: [9, 8, 7],
          standardDefinitionsToml: { 'std-1': 'toml' },
        }}
        onDone={onDone}
      />,
    );

    fireEvent.click(screen.getByTestId('merchant-approve-btn'));
    expect(await screen.findByText(/storage write error/i)).toBeInTheDocument();
    expect(screen.queryByTestId('merchant-approved-badge')).not.toBeInTheDocument();

    expect(screen.getByTestId('pending-commit-leave-warning')).toBeInTheDocument();
    fireEvent.click(
      screen.getByRole('button', { name: /Leave without accepting|Ohne Annahme verlassen/i }),
    );
    expect(onDone).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: /Leave anyway|Trotzdem verlassen/i }));
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it('ToleranceConfirmationModal trims whitespace around IMPORT confirmation', async () => {
    let calls = 0;
    (invoke as Mock).mockImplementation(async (cmd: string) => {
      if (cmd === 'get_voucher_summaries') return [];
      if (cmd === 'receive_bundle') {
        calls += 1;
        if (calls === 1) {
          throw {
            code: 'error.transfer.bundleRecoveryZone',
            message: 'Recovery zone hard warning',
          };
        }
        return {
          ...payload,
          newlyCommitted: true,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: false,
            isGoodsReleaseAuthorized: true,
          },
        };
      }
      return undefined;
    });

    render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          purchaseId: 'bundle-rec-1',
          newlyCommitted: false,
          isReplay: false,
          checkoutVerdict: {
            outcome: 'OfflineOnly',
            canReleaseGoodsAutomatically: false,
            requiresMerchantApproval: true,
            isGoodsReleaseAuthorized: false,
          },
        }}
        pendingCommit={{
          bundleData: [1, 2, 3],
          standardDefinitionsToml: { 'std-1': 'toml' },
        }}
        onDone={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId('merchant-approve-btn'));

    const dialog = await screen.findByRole('dialog');
    const input = dialog.querySelector('input') as HTMLInputElement;
    expect(input).toBeInTheDocument();
    const importBtn = screen.getByRole('button', { name: /Import Anyway/i });
    expect(importBtn).toBeDisabled();

    fireEvent.change(input, { target: { value: '  import  ' } });
    expect(importBtn).not.toBeDisabled();
  });

  it('renders expired-redeem courtesy notice with days and retention warning when hasExpiredRedeem is true', () => {
    const { rerender } = render(
      <ReceiveSuccessView
        payload={{
          ...payload,
          hasExpiredRedeem: true,
          maxExpiredDays: 7,
          anyPastL2Retention: true,
        }}
        onDone={vi.fn()}
      />,
    );

    const notice = screen.getByTestId('expired-redeem-courtesy-notice');
    expect(notice).toHaveTextContent(/7\s+(?:Tage|days)/i);
    expect(notice).toHaveTextContent(/Online-Prüffenster|online verification window/i);

    rerender(
      <ReceiveSuccessView
        payload={{
          ...payload,
          hasExpiredRedeem: false,
        }}
        onDone={vi.fn()}
      />,
    );
    expect(screen.queryByTestId('expired-redeem-courtesy-notice')).not.toBeInTheDocument();
  });

  it('Simple Mode shows transfer details (amount + sender + purpose) first above a single status card with zero L1/L2 jargon', () => {
    const { container } = render(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            senderProfileName: 'Alice Honey',
            notes: '2 jars of honey',
            checkoutVerdict: {
              outcome: 'Confirmed',
              canReleaseGoodsAutomatically: true,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: true,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    const detailsCard = screen.getByTestId('receive-transfer-details-card');
    const simpleCard = screen.getByTestId('simple-status-card');
    expect(Boolean(detailsCard.compareDocumentPosition(simpleCard) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
    expect(detailsCard).toHaveTextContent('Alice Honey');
    expect(detailsCard).toHaveTextContent('2 jars of honey');
    expect(screen.queryByTestId('two-pillar-security')).not.toBeInTheDocument();
    expect(screen.queryByTestId('goods-release-card')).not.toBeInTheDocument();
    expect(container.textContent).not.toMatch(/\bL1\b|\bL2\b|Quorum|Shard|Stufe 1|Stufe 2/i);
  });

  it('Simple Mode surfaces reducedGuarantorProtection, Yellow/Offline trust approval, and Quarantine warnings', () => {
    const { rerender, container } = render(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Confirmed',
              canReleaseGoodsAutomatically: true,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: true,
              reducedGuarantorProtection: true,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.getByTestId('simple-reduced-guarantor-warning')).toBeInTheDocument();

    rerender(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Yellow:Limited',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.getByTestId('merchant-approve-btn')).toBeInTheDocument();
    expect(container.textContent).not.toMatch(/Kassierer|Stufe 1|Stufe 2/i);

    rerender(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            checkoutVerdict: {
              outcome: 'Quarantined:Double spend',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: false,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(/WARE NICHT HERAUSGEBEN|DO NOT HAND OVER GOODS/i);
  });

  it('shows replay warning in top hero instead of green completion when isReplay is true without quarantine, and localizes English OfflineOnly merchantWarning', () => {
    const { rerender } = render(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            isReplay: true,
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    const h1 = screen.getByRole('heading', { level: 1 });
    expect(h1).toHaveTextContent(/Already Processed|Bereits verbucht/i);
    expect(h1).not.toHaveTextContent(/Transfer Complete|Übertragung abgeschlossen/i);

    rerender(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            newlyCommitted: false,
            checkoutVerdict: {
              outcome: 'OfflineOnly',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: true,
              isGoodsReleaseAuthorized: false,
              merchantWarning: 'Offline-only voucher (N = 0). Goods release requires explicit personal trust approval.',
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.queryByText(/Offline-only voucher \(N = 0\)/)).not.toBeInTheDocument();
    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(/No sync service connection|Keine Verbindung zu einem Sync-Dienst/i);
  });

  it('never shows yellow witness reassurance together with red quarantined/victim warning when both witness summary and quarantine verdict exist', () => {
    const { rerender } = render(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            conflictSummaries: [
              {
                proofId: 'proof-mix-1',
                offenderId: 'did:key:zOffender',
                forkPointPrevHash: '00'.repeat(32),
                reportTimestamp: '2026-01-01T00:00:00Z',
                conflictRole: 'witness',
                localOverride: false,
                endorsementCount: 1,
                isTestVoucher: false,
              },
            ],
            checkoutVerdict: {
              outcome: 'Quarantined:Double spend',
              canReleaseGoodsAutomatically: false,
              requiresMerchantApproval: false,
              isGoodsReleaseAuthorized: false,
            },
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(screen.getByTestId('goods-release-card')).toHaveTextContent(
      /WARE NICHT HERAUSGEBEN|DO NOT HAND OVER GOODS/i,
    );
    expect(
      screen.queryByText(/Security Insight: Fraud Detected Elsewhere|Sicherheits-Information: Betrug an anderer Stelle erkannt/i),
    ).not.toBeInTheDocument();

    // Positive baseline: pure unquarantined witness still shows reassurance without red goods block
    rerender(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            conflictSummaries: [
              {
                proofId: 'proof-wit-only',
                offenderId: 'did:key:zOffender',
                forkPointPrevHash: '00'.repeat(32),
                reportTimestamp: '2026-01-01T00:00:00Z',
                conflictRole: 'witness',
                localOverride: false,
                endorsementCount: 1,
                isTestVoucher: false,
              },
            ],
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    expect(
      screen.getByText(/Security Insight: Fraud Detected Elsewhere|Sicherheits-Information: Betrug an anderer Stelle erkannt/i),
    ).toBeInTheDocument();
    expect(screen.queryByText(/WARE NICHT HERAUSGEBEN|DO NOT HAND OVER GOODS/i)).not.toBeInTheDocument();
  });

  it('resets parent main scrollTop to 0 when transitioning from scrolled preview to quarantine warning and omits walletUpdated footer', () => {
    const quarantinedPayload: ReceiveSuccessPayload = {
      ...payload,
      newlyCommitted: true,
      conflictSummaries: [
        {
          proofId: 'proof-scroll-1',
          offenderId: 'did:key:zOffender',
          forkPointPrevHash: '00'.repeat(32),
          reportTimestamp: '2026-01-01T00:00:00Z',
          conflictRole: 'victim',
          localOverride: false,
          endorsementCount: 0,
          isTestVoucher: false,
        },
      ],
      checkoutVerdict: {
        outcome: 'Quarantined:Double spend',
        canReleaseGoodsAutomatically: false,
        requiresMerchantApproval: false,
        isGoodsReleaseAuthorized: false,
      },
    };

    const { rerender } = render(
      <main data-testid="scroll-container">
        <UiModeProvider initialMode="simple">
          <ReceiveSuccessView
            payload={{ ...payload, newlyCommitted: false }}
            onApproveOnTrust={vi.fn()}
            onDone={vi.fn()}
          />
        </UiModeProvider>
      </main>,
    );

    const mainEl = screen.getByTestId('scroll-container');
    mainEl.scrollTop = 480;

    // Opening an in-page confirmation modal with unchanged payload preserves current scrollTop
    fireEvent.click(screen.getByRole('button', { name: /Ohne Annahme verlassen|Leave without/i }));
    expect(mainEl.scrollTop).toBe(480);

    rerender(
      <main data-testid="scroll-container">
        <UiModeProvider initialMode="simple">
          <ReceiveSuccessView payload={quarantinedPayload} onDone={vi.fn()} />
        </UiModeProvider>
      </main>,
    );

    expect(mainEl.scrollTop).toBe(0);
    expect(screen.queryByText(/Profil aktualisiert|Wallet updated/i)).not.toBeInTheDocument();
  });

  it('ws7: renders amber past-retention warning independently without expired-redeem title', () => {
    render(
      <UiModeProvider initialMode="simple">
        <ReceiveSuccessView
          payload={{
            ...payload,
            hasExpiredRedeem: false,
            anyPastL2Retention: true,
          }}
          onDone={vi.fn()}
        />
      </UiModeProvider>,
    );

    const notice = screen.getByTestId('expired-redeem-courtesy-notice');
    expect(notice).toHaveClass('bg-amber-50');
    expect(notice).toHaveTextContent(/Online-Prüffenster|online verification window/i);
    expect(screen.queryByText(/Abgelaufener Gutschein|Expired voucher/i)).not.toBeInTheDocument();
  });
});
