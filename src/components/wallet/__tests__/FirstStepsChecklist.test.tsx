import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { FirstStepsChecklist } from '../FirstStepsChecklist';
import {
    OPEN_PROFILE_EDITOR_EVENT,
    OPEN_SETUP_CHECKLIST_EVENT,
} from '../../../utils/syncEvents';

const mockNavigate = vi.fn();

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
    }),
}));

const translations: Record<string, string> = {
    'dashboard.firstStepsTitle': 'Erste Schritte',
    'dashboard.stepsProgress': '{{completed}} von {{total}} erledigt',
};

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (
            key: string,
            defaultOrOptions?: string | Record<string, unknown>,
            options?: Record<string, unknown>,
        ) => {
            const opts = (typeof defaultOrOptions === 'object' ? defaultOrOptions : options) || {};
            let text = typeof defaultOrOptions === 'string' ? defaultOrOptions : translations[key] || key;
            for (const [k, v] of Object.entries(opts)) {
                text = text.replace(new RegExp(`{{${k}}}`, 'g'), String(v));
            }
            return text;
        },
    }),
}));

const FULL_PROFILE = {
    id: 'did:key:user1',
    firstName: 'Alice',
    geo: ['48.13:11.58:20'],
};

describe('FirstStepsChecklist Component', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.clear();
    });

    it('renders compact 3-item preview when core steps are uncompleted and opens full checklist via button', () => {
        const fullChecklistListener = vi.fn();
        window.addEventListener(OPEN_SETUP_CHECKLIST_EVENT, fullChecklistListener);
        try {
            render(
                <FirstStepsChecklist
                    hasBackup={false}
                    hasContact={true}
                    hasVoucher={false}
                    hasSync={false}
                    hasIdentityRecovery={false}
                    userId="did:key:user1"
                />,
            );

            expect(screen.getByTestId('first-steps-checklist')).toBeInTheDocument();
            expect(screen.getByText('Erste Schritte')).toBeInTheDocument();
            expect(screen.getByText('1 von 8 erledigt')).toBeInTheDocument();

            // Shows next 3 uncompleted core steps
            expect(screen.getByTestId('checklist-step-backup')).toBeInTheDocument();
            expect(screen.getByTestId('checklist-step-recovery')).toBeInTheDocument();
            expect(screen.getByTestId('checklist-step-profileCard')).toBeInTheDocument();
            expect(screen.queryByTestId('checklist-step-sync')).not.toBeInTheDocument();

            fireEvent.click(screen.getByTestId('open-full-checklist-button'));
            expect(fullChecklistListener).toHaveBeenCalledTimes(1);
        } finally {
            window.removeEventListener(OPEN_SETUP_CHECKLIST_EVENT, fullChecklistListener);
        }
    });

    it('suppresses render while isLoading is true to prevent initial flash', () => {
        render(
            <FirstStepsChecklist
                isLoading={true}
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
            />,
        );

        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
    });

    it('navigates or opens profile editor when clicking preview steps', () => {
        const profileEditorListener = vi.fn();
        window.addEventListener(OPEN_PROFILE_EDITOR_EVENT, profileEditorListener);
        try {
            render(
                <FirstStepsChecklist
                    hasBackup={false}
                    hasIdentityRecovery={false}
                    hasContact={false}
                    hasVoucher={false}
                    hasSync={false}
                    userId="did:key:user1"
                />,
            );

            fireEvent.click(screen.getByTestId('checklist-step-backup'));
            expect(mockNavigate).toHaveBeenCalledWith({
                view: 'settings',
                initialSection: 'backup',
            });

            fireEvent.click(screen.getByTestId('checklist-step-recovery'));
            expect(mockNavigate).toHaveBeenCalledWith({
                view: 'settings',
                initialSection: 'security',
            });

            fireEvent.click(screen.getByTestId('checklist-step-profileCard'));
            expect(profileEditorListener).toHaveBeenCalledTimes(1);
        } finally {
            window.removeEventListener(OPEN_PROFILE_EDITOR_EVENT, profileEditorListener);
        }
    });

    it('hides automatically once all 6 core steps are complete even when optional extras remain open', () => {
        render(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                hasContact={true}
                hasRatedContact={true}
                hasVoucher={true}
                hasSync={false}
                hasQuickPin={false}
                userId="did:key:user1"
            />,
        );

        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
    });

    it('is hidden automatically when all 8 steps are completed', () => {
        render(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                hasContact={true}
                hasRatedContact={true}
                hasVoucher={true}
                hasSync={true}
                hasQuickPin={true}
                userId="did:key:user1"
            />,
        );

        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
    });

    it('keeps recovery step visible when hasIdentityRecovery is false and routes click to security section', () => {
        render(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasContact={true}
                hasRatedContact={true}
                hasVoucher={true}
                hasSync={true}
                hasQuickPin={true}
                hasIdentityRecovery={false}
                userId="did:key:user1"
            />,
        );

        expect(screen.getByTestId('first-steps-checklist')).toBeInTheDocument();
        expect(screen.getByText('7 von 8 erledigt')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('checklist-step-recovery'));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'settings', initialSection: 'security' });
    });

    it('remains visible when a contact exists without a trust rating and routes to address_book', () => {
        render(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                contactsCount={1}
                hasContact={true}
                hasRatedContact={false}
                hasVoucher={true}
                hasSync={true}
                hasQuickPin={true}
                userId="did:key:user1"
            />,
        );

        expect(screen.getByTestId('first-steps-checklist')).toBeInTheDocument();
        expect(screen.getByText('7 von 8 erledigt')).toBeInTheDocument();
        fireEvent.click(screen.getByTestId('checklist-step-contact'));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'address_book' });
    });

    it('is dismissed when clicking the X button and persists in localStorage', () => {
        const onDismiss = vi.fn();
        const { unmount } = render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
                onDismiss={onDismiss}
            />,
        );

        expect(screen.getByTestId('first-steps-checklist')).toBeInTheDocument();
        fireEvent.click(screen.getByTestId('dismiss-checklist-button'));

        expect(onDismiss).toHaveBeenCalled();
        expect(localStorage.getItem('humoco_first_steps_dismissed_did:key:user1')).toBe('true');
        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();

        unmount();
        render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
            />,
        );
        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
    });

    it('isolates dismissal state per userId and falls back to profileScope', () => {
        const first = render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
            />,
        );
        fireEvent.click(screen.getByTestId('dismiss-checklist-button'));
        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
        first.unmount();

        const second = render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user2"
            />,
        );
        expect(screen.getByTestId('first-steps-checklist')).toBeInTheDocument();
        second.unmount();

        render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                profileScope="profile-a"
            />,
        );
        fireEvent.click(screen.getByTestId('dismiss-checklist-button'));
        expect(localStorage.getItem('humoco_first_steps_dismissed_profile-a')).toBe('true');
    });

    it('activates checklist steps via Enter and Space keys', () => {
        render(
            <FirstStepsChecklist
                hasBackup={false}
                hasIdentityRecovery={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
            />,
        );

        fireEvent.keyDown(screen.getByTestId('checklist-step-backup'), { key: 'Enter' });
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'settings', initialSection: 'backup' });

        fireEvent.keyDown(screen.getByTestId('checklist-step-recovery'), { key: ' ' });
        expect(mockNavigate).toHaveBeenCalledWith({
            view: 'settings',
            initialSection: 'security',
        });
    });

    it('renders zero-sync quick start above the step grid and wires both action buttons', () => {
        const onConnectStarterSync = vi.fn();
        render(
            <FirstStepsChecklist
                hasBackup={false}
                hasIdentityRecovery={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
                showZeroSyncQuickStart={true}
                onConnectStarterSync={onConnectStarterSync}
            />,
        );

        const checklist = screen.getByTestId('first-steps-checklist');
        const quickStart = screen.getByTestId('dashboard-zero-sync-card');
        const firstStepTile = screen.getByTestId('checklist-step-backup');

        expect(checklist).toContainElement(quickStart);
        expect(
            Boolean(quickStart.compareDocumentPosition(firstStepTile) & Node.DOCUMENT_POSITION_FOLLOWING),
        ).toBe(true);

        fireEvent.click(screen.getByTestId('dashboard-connect-starter-btn'));
        expect(onConnectStarterSync).toHaveBeenCalledTimes(1);

        fireEvent.click(screen.getByTestId('dashboard-open-sync-settings-btn'));
        expect(mockNavigate).toHaveBeenCalledWith({ view: 'settings', initialSection: 'sync' });
    });

    it('suppresses duplicate checklist-step-sync tile while zero-sync quick start is shown', () => {
        // Positive baseline: with 5 of 6 core steps done and quick start OFF, sync tile appears in the 3-step preview
        const { rerender } = render(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                hasContact={true}
                hasRatedContact={true}
                hasVoucher={false}
                hasSync={false}
                hasQuickPin={false}
                userId="did:key:user1"
                showZeroSyncQuickStart={false}
            />,
        );

        expect(screen.getByTestId('checklist-step-sync')).toBeInTheDocument();
        expect(screen.getByText('5 von 8 erledigt')).toBeInTheDocument();

        // With zero-sync quick start ON, sync tile must be filtered out while progress stays 5/8
        rerender(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                hasContact={true}
                hasRatedContact={true}
                hasVoucher={false}
                hasSync={false}
                hasQuickPin={false}
                userId="did:key:user1"
                showZeroSyncQuickStart={true}
            />,
        );

        expect(screen.getByTestId('dashboard-zero-sync-card')).toBeInTheDocument();
        expect(screen.queryByTestId('checklist-step-sync')).not.toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-voucher')).toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-quickPin')).toBeInTheDocument();
        expect(screen.getByText('5 von 8 erledigt')).toBeInTheDocument();

        // With 4 of 6 core steps done, filtering sync out must backfill the 3rd slot with quickPin
        rerender(
            <FirstStepsChecklist
                profile={FULL_PROFILE}
                hasBackup={true}
                hasIdentityRecovery={true}
                hasContact={false}
                hasRatedContact={false}
                hasVoucher={false}
                hasSync={false}
                hasQuickPin={false}
                userId="did:key:user1"
                showZeroSyncQuickStart={true}
            />,
        );

        expect(screen.queryByTestId('checklist-step-sync')).not.toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-contact')).toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-voucher')).toBeInTheDocument();
        expect(screen.getByTestId('checklist-step-quickPin')).toBeInTheDocument();
    });

    it('dismissing first-steps-checklist hides the integrated zero-sync quick start together with the card', () => {
        render(
            <FirstStepsChecklist
                hasBackup={false}
                hasContact={false}
                hasVoucher={false}
                hasSync={false}
                userId="did:key:user1"
                showZeroSyncQuickStart={true}
            />,
        );

        expect(screen.getByTestId('dashboard-zero-sync-card')).toBeInTheDocument();
        fireEvent.click(screen.getByTestId('dismiss-checklist-button'));
        expect(screen.queryByTestId('first-steps-checklist')).not.toBeInTheDocument();
        expect(screen.queryByTestId('dashboard-zero-sync-card')).not.toBeInTheDocument();
    });
});
