import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { GuarantorClaimPanel } from '../GuarantorClaimPanel';
import { backupService } from '../../../services/backupService';
import type { ProtectActionFn } from '../../../utils/fileIo';
import type { AppConfigDto, VoucherDetails, VoucherSignature } from '../../../types';

vi.mock('../../../services/backupService', () => ({
    backupService: {
        reconcileRestoredWalletL2: vi.fn(),
    },
}));

vi.mock('../../../services/voucherService', () => ({
    voucherService: {
        createGuarantorClaimBundle: vi.fn(),
    },
}));

describe('GuarantorClaimPanel L2 reconciliation guard', () => {
    const baseDetails: VoucherDetails = {
        localInstanceId: 'inst-1',
        status: 'active',
        currentAmount: '50.00',
        transactionCount: 1,
        signaturesCount: 2,
        isTestVoucher: false,
        displayCurrency: 'Taler',
        displayStandardName: 'FreeTaler',
        allowPartialTransfers: true,
        voucher: {
            voucherId: 'v-12345678',
            voucherStandard: { uuid: 'std-1', name: 'FreeTaler' },
            nominalValue: { amount: '50.00', unit: 'Taler' },
            creatorId: 'did:key:zCreator',
            creationDate: '2026-01-01T00:00:00Z',
            validUntil: '2027-01-01T00:00:00Z',
            transactions: [],
            signatures: [],
        },
    } as unknown as VoucherDetails;

    const guarantorSignatures: VoucherSignature[] = [
        {
            signerId: 'did:key:zGuarantor1',
            role: 'guarantor',
            details: { firstName: 'Gabi', lastName: 'Bürgin' },
        } as unknown as VoucherSignature,
    ];

    const blockedConfig: AppConfigDto = {
        lifecycle: {
            pendingRestoreL2Reconciliation: true,
            walletSyncAlert: null,
        },
        uiPreferences: { uiMode: 'simple' },
    } as unknown as AppConfigDto;

    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('keeps L2 block active and emits error feedback until pendingRestoreL2Reconciliation clears', async () => {
        const onFeedback = vi.fn();
        const onRefreshDetails = vi.fn().mockResolvedValue(undefined);
        const protectAction: ProtectActionFn = async (cb) => cb('pw-123');

        vi.mocked(backupService.reconcileRestoredWalletL2)
            .mockResolvedValueOnce({
                activeVoucherQueriesCount: 0,
                reconciledSpentCount: 0,
                l2ReconciliationStatus: 'reconciled',
                pendingRestoreL2Reconciliation: true,
            })
            .mockResolvedValueOnce({
                activeVoucherQueriesCount: 1,
                reconciledSpentCount: 0,
                l2ReconciliationStatus: 'reconciled',
                pendingRestoreL2Reconciliation: false,
            });

        render(
            <GuarantorClaimPanel
                details={baseDetails}
                guarantorSignatures={guarantorSignatures}
                allowPartialTransfers={true}
                config={blockedConfig}
                protectAction={protectAction}
                findMatchingStandardToml={vi.fn().mockResolvedValue('name = "FreeTaler"')}
                onClose={vi.fn()}
                onFeedback={onFeedback}
                onRefreshDetails={onRefreshDetails}
            />
        );

        const reconcileBtn = screen.getByRole('button', {
            name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
        });

        // Attempt 1: still pending -> stays blocked, emits error, does NOT refresh/clear
        fireEvent.click(reconcileBtn);
        await waitFor(() => {
            expect(onFeedback).toHaveBeenCalledWith(
                expect.objectContaining({
                    type: 'error',
                    msg: expect.stringMatching(/reconciliation is still incomplete|noch nicht abgeschlossen/i),
                })
            );
        });
        expect(onRefreshDetails).not.toHaveBeenCalled();
        expect(
            screen.getByRole('button', {
                name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
            })
        ).toBeInTheDocument();

        // Attempt 2: pendingRestoreL2Reconciliation becomes false -> lifts local block & refreshes
        fireEvent.click(reconcileBtn);
        await waitFor(() => {
            expect(onRefreshDetails).toHaveBeenCalledTimes(1);
            expect(
                screen.queryByRole('button', {
                    name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
                })
            ).not.toBeInTheDocument();
        });
    });

    it('hides L2 reconcile button and blocks claim submission when walletSyncAlert is fork_detected', () => {
        const forkBlockedConfig: AppConfigDto = {
            lifecycle: {
                pendingRestoreL2Reconciliation: true,
                walletSyncAlert: {
                    kind: 'fork_detected',
                    mirrorWriteUrl: 'https://sync.example/sync.php',
                    localEpoch: 2,
                    localTxNonce: 5,
                    remoteEpoch: 3,
                    remoteTxNonce: 6,
                    detectedAt: '2026-11-30T00:00:00Z',
                    hasSignedAckProof: false,
                },
            },
            uiPreferences: { uiMode: 'simple' },
        } as unknown as AppConfigDto;

        render(
            <GuarantorClaimPanel
                details={baseDetails}
                guarantorSignatures={guarantorSignatures}
                allowPartialTransfers={true}
                config={forkBlockedConfig}
                protectAction={async (cb) => cb('pw-123')}
                findMatchingStandardToml={vi.fn().mockResolvedValue('name = "FreeTaler"')}
                onClose={vi.fn()}
                onFeedback={vi.fn()}
                onRefreshDetails={vi.fn().mockResolvedValue(undefined)}
            />
        );

        expect(
            screen.getByText(
                /Abweichender Synchronisationsstand erkannt|Conflicting sync state detected/i
            )
        ).toBeInTheDocument();
        expect(
            screen.queryByRole('button', {
                name: /Reconcile online now|Jetzt online abgleichen|profile\.backupRestoreReconcileL2Btn/i,
            })
        ).not.toBeInTheDocument();
        expect(screen.getByRole('button', { name: /Export|Claim|erstellen/i })).toBeDisabled();
    });
});
