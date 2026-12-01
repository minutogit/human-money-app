import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { IdentityRecoveryCard } from '../IdentityRecoveryCard';
import { recoveryService } from '../../../services/recoveryService';
import { openFileAsBytes, saveBytesToFile } from '../../../utils/fileIo';

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        protectAction: async <T,>(fn: (pwd: string | null) => Promise<T>) => await fn('test-pass'),
    }),
}));

vi.mock('../../../services/recoveryService', () => ({
    recoveryService: {
        getRecoveryProtectionStatus: vi.fn(),
        exportGuardianSharePackage: vi.fn(),
        importRecoveryPackage: vi.fn(),
        revokeSocialRecovery: vi.fn(),
    },
}));

vi.mock('../../../utils/fileIo', () => ({
    openFileAsBytes: vi.fn(),
    saveBytesToFile: vi.fn(),
}));

vi.mock('../../auth/GuardianSetupModal', () => ({
    GuardianSetupModal: () => null,
}));

vi.mock('../../auth/EmergencyKitModal', () => ({
    EmergencyKitModal: () => null,
}));

describe('IdentityRecoveryCard (.hmcrec offline packages)', () => {
    beforeEach(() => {
        vi.resetAllMocks();
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockResolvedValue({
            hasVoucher: true,
            hasIdentityRecovery: true,
            confirmedGuardiansCount: 1,
            requiredThreshold: 2,
            emergencySheetConfirmedAt: 1700000000,
            syncBackupCount: 0,
            hasSyncBackup: false,
            hasLocalBackup: false,
            hasVoucherBackup: false,
            questionIds: [1, 2, 3],
            guardians: [
                {
                    userId: 'did:key:zBobPending',
                    displayName: 'Bob',
                    shareIndex: 1,
                    status: { status: 'pending' },
                    assignedAt: 1700000000,
                    lastContactedAt: null,
                    isStale90d: false,
                    updatedAt: 1700000000,
                },
                {
                    userId: 'did:key:zCarolConfirmed',
                    displayName: 'Carol',
                    shareIndex: 2,
                    status: { status: 'confirmed', ackedAt: 1700000100 },
                    assignedAt: 1700000000,
                    lastContactedAt: 1700000100,
                    isStale90d: false,
                    updatedAt: 1700000100,
                },
            ],
            guardianWards: [],
        });
    });

    it('exports .hmcrec only for pending guardians and imports ACK packages to refresh status', async () => {
        vi.mocked(recoveryService.exportGuardianSharePackage).mockResolvedValue({
            packageBytes: [1, 2, 3],
            suggestedFilename: 'recovery_share_Bob.hmcrec',
            guardianDid: 'did:key:zBobPending',
            guardianDisplayName: 'Bob',
        });
        vi.mocked(saveBytesToFile).mockResolvedValue({ path: '/tmp/recovery_share_Bob.hmcrec', downloaded: false });
        vi.mocked(openFileAsBytes).mockResolvedValue({ path: '/tmp/recovery_ack_Bob.hmcrec', bytes: [9, 8, 7] });
        vi.mocked(recoveryService.importRecoveryPackage).mockResolvedValue({
            kind: 'guardian_ack',
            guardianDid: 'did:key:zBobPending',
            confirmedCount: 2,
            requiredThreshold: 2,
            totalGuardians: 2,
        });

        render(<IdentityRecoveryCard />);

        // Expand management details to reveal guardian list and export/import actions
        const manageToggle = await screen.findByTestId('identity-recovery-manage-toggle');
        fireEvent.click(manageToggle);

        const exportBobBtn = await screen.findByTestId('export-guardian-share-btn-did:key:zBobPending');
        expect(screen.queryByTestId('export-guardian-share-btn-did:key:zCarolConfirmed')).toBeNull();

        fireEvent.click(exportBobBtn);
        await waitFor(() => {
            expect(recoveryService.exportGuardianSharePackage).toHaveBeenCalledWith(
                'did:key:zBobPending',
                'test-pass',
            );
            expect(saveBytesToFile).toHaveBeenCalledWith(
                [1, 2, 3],
                expect.objectContaining({ defaultFilename: 'recovery_share_Bob.hmcrec' }),
            );
        });

        const importAckBtn = screen.getByTestId('import-recovery-ack-btn');
        fireEvent.click(importAckBtn);
        await waitFor(() => {
            expect(recoveryService.importRecoveryPackage).toHaveBeenCalledWith([9, 8, 7], 'test-pass');
            expect(recoveryService.getRecoveryProtectionStatus).toHaveBeenCalledTimes(2);
        });
    });

    it('uses Android open/save emergency sheet labels on Android and keeps Print button on Desktop', async () => {
        const uaSpy = vi.spyOn(window.navigator, 'userAgent', 'get').mockReturnValue(
            'Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36 Mobile Safari/537.36'
        );
        try {
            const { unmount } = render(<IdentityRecoveryCard />);
            const manageToggle = await screen.findByTestId('identity-recovery-manage-toggle');
            fireEvent.click(manageToggle);

            expect(await screen.findByText(/Open \/ save emergency sheet/i)).toBeInTheDocument();
            expect(screen.getByText(/Save a 1-page offline emergency sheet/i)).toBeInTheDocument();
            expect(screen.queryByText(/Print Emergency Sheet/i)).toBeNull();
            expect(screen.getByTestId('identity-recovery-header-title')).not.toHaveClass('truncate');
            unmount();

            uaSpy.mockReturnValue('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36');
            render(<IdentityRecoveryCard />);
            const desktopToggle = await screen.findByTestId('identity-recovery-manage-toggle');
            fireEvent.click(desktopToggle);
            expect(await screen.findByText(/Print Emergency Sheet/i)).toBeInTheDocument();
        } finally {
            uaSpy.mockRestore();
        }
    });
});
