import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { ChangePasswordSection } from '../ChangePasswordSection';
import { AppAccessCard } from '../AppAccessCard';
import { authService } from '../../../services/authService';

const mockRefreshSessionStatus = vi.fn().mockResolvedValue(undefined);
const mockProtectAction = vi.fn();

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        folderName: 'alice_folder',
        accessMode: 'full',
        elevateSession: vi.fn(),
        refreshSessionStatus: mockRefreshSessionStatus,
        protectAction: mockProtectAction,
    }),
}));

vi.mock('../../../services/authService', () => ({
    authService: {
        changeProfilePassword: vi.fn(),
        getProfilePinStatus: vi.fn(),
        enableProfilePin: vi.fn(),
        disableProfilePin: vi.fn(),
    },
}));

describe('ChangePasswordSection & AppAccessCard', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockRefreshSessionStatus.mockResolvedValue(undefined);
        vi.mocked(authService.getProfilePinStatus).mockResolvedValue({
            enabled: true,
            scope: 'dailyPay',
            failedAttempts: 0,
            maxAttempts: 5,
            remainingAttempts: 5,
        });
    });

    it('submits untrimmed passwords directly without protectAction and notifies PIN reset only when pinWasReset is true', async () => {
        const onPinReset = vi.fn();
        vi.mocked(authService.changeProfilePassword).mockResolvedValue({
            sessionStatus: {
                isUnlocked: true,
                hasCachedSession: false,
                accessMode: 'full',
                baseAccessMode: 'full',
            },
            pinWasReset: true,
        });

        render(<ChangePasswordSection hasQuickPin={true} onPinReset={onPinReset} />);
        fireEvent.click(screen.getByTestId('change-password-open-btn'));

        expect(screen.getByTestId('change-password-pin-warning')).toBeInTheDocument();

        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: '  oldPw!  ' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: '  newSecret99!  ' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: '  newSecret99!  ' },
        });
        fireEvent.submit(screen.getByTestId('change-password-form'));

        await waitFor(() => {
            expect(authService.changeProfilePassword).toHaveBeenCalledWith(
                '  oldPw!  ',
                '  newSecret99!  ',
                'alice_folder'
            );
        });
        expect(mockProtectAction).not.toHaveBeenCalled();
        expect(mockRefreshSessionStatus).toHaveBeenCalledTimes(1);
        expect(onPinReset).toHaveBeenCalledTimes(1);
        expect(screen.getByTestId('change-password-success')).toHaveTextContent(
            'Master password changed. Your Quick PIN was reset for security reasons.'
        );
    });

    it('shows standard success message and skips onPinReset when pinWasReset is false', async () => {
        const onPinReset = vi.fn();
        vi.mocked(authService.changeProfilePassword).mockResolvedValue({
            sessionStatus: {
                isUnlocked: true,
                hasCachedSession: false,
                accessMode: 'full',
                baseAccessMode: 'full',
            },
            pinWasReset: false,
        });

        render(<ChangePasswordSection hasQuickPin={false} onPinReset={onPinReset} />);
        fireEvent.click(screen.getByTestId('change-password-open-btn'));
        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: 'OldMaster1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.submit(screen.getByTestId('change-password-form'));

        await waitFor(() => {
            expect(screen.getByTestId('change-password-success')).toHaveTextContent(
                'Master password changed successfully.'
            );
        });
        expect(onPinReset).not.toHaveBeenCalled();
    });

    it('validates same password, mismatch, and min length without calling backend', async () => {
        render(<ChangePasswordSection hasQuickPin={false} />);
        fireEvent.click(screen.getByTestId('change-password-open-btn'));
        expect(screen.queryByTestId('change-password-pin-warning')).not.toBeInTheDocument();

        const submitBtn = screen.getByTestId('change-password-submit-btn');

        // Same password blocked
        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: 'Password123!' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'Password123!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'Password123!' },
        });
        expect(screen.getByTestId('change-password-same-error')).toBeInTheDocument();
        expect(submitBtn).toBeDisabled();

        // Short password (<8) blocked
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'Short1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'Short1!' },
        });
        expect(submitBtn).toBeDisabled();

        // Mismatch blocked
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'LongEnough1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'Different1!' },
        });
        expect(submitBtn).toBeDisabled();
        expect(authService.changeProfilePassword).not.toHaveBeenCalled();
    });

    it('keeps form open on backend error without calling onPinReset', async () => {
        const onPinReset = vi.fn();
        vi.mocked(authService.changeProfilePassword).mockRejectedValue({
            code: 'error.auth.invalidPassword',
            message: 'Authentication failed',
        });

        render(<ChangePasswordSection hasQuickPin={true} onPinReset={onPinReset} />);
        fireEvent.click(screen.getByTestId('change-password-open-btn'));
        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: 'WrongMaster1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'ValidNewMaster1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'ValidNewMaster1!' },
        });
        fireEvent.submit(screen.getByTestId('change-password-form'));

        await waitFor(() => {
            expect(screen.getByRole('alert')).toBeInTheDocument();
        });
        expect(screen.getByTestId('change-password-form')).toBeInTheDocument();
        expect(onPinReset).not.toHaveBeenCalled();
    });

    it('AppAccessCard triggers QuickPinCard status refresh when password change resets PIN', async () => {
        vi.mocked(authService.changeProfilePassword).mockResolvedValue({
            sessionStatus: {
                isUnlocked: true,
                hasCachedSession: false,
                accessMode: 'full',
                baseAccessMode: 'full',
            },
            pinWasReset: true,
        });

        render(
            <AppAccessCard
                inputId="access-timeout-input"
                sessionTimeoutSeconds={600}
                hasQuickPin={true}
                onSaveTimeout={vi.fn()}
            />
        );

        await waitFor(() => {
            expect(authService.getProfilePinStatus).toHaveBeenCalledTimes(1);
        });

        vi.mocked(authService.getProfilePinStatus).mockResolvedValueOnce({
            enabled: false,
            scope: null,
            failedAttempts: 0,
            maxAttempts: 5,
            remainingAttempts: 5,
        });

        fireEvent.click(screen.getByTestId('change-password-open-btn'));
        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: 'OldMaster1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.submit(screen.getByTestId('change-password-form'));

        await waitFor(() => {
            expect(authService.getProfilePinStatus).toHaveBeenCalledTimes(2);
        });
        expect(screen.getByTestId('quick-pin-status-badge')).toHaveTextContent(
            'Not configured'
        );
    });

    it('refreshes session status and resets PIN state in UI on UncertainOutcome error', async () => {
        const onPinReset = vi.fn();
        vi.mocked(authService.changeProfilePassword).mockRejectedValue({
            code: 'error.storage.uncertainOutcome',
            message: 'Uncertain commit',
        });

        render(<ChangePasswordSection hasQuickPin={true} onPinReset={onPinReset} />);

        fireEvent.click(screen.getByTestId('change-password-open-btn'));
        fireEvent.change(screen.getByTestId('change-password-current-input'), {
            target: { value: 'OldMaster1!' },
        });
        fireEvent.change(screen.getByTestId('change-password-new-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.change(screen.getByTestId('change-password-confirm-input'), {
            target: { value: 'NewMaster2!' },
        });
        fireEvent.submit(screen.getByTestId('change-password-form'));

        await waitFor(() => {
            expect(mockRefreshSessionStatus).toHaveBeenCalledTimes(1);
            expect(onPinReset).toHaveBeenCalledTimes(1);
        });
        expect(
            screen.getByText(/The operation may already have been committed|möglicherweise bereits gespeichert/i)
        ).toBeInTheDocument();
    });
});
