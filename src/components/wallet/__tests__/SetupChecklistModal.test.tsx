import { render, screen, fireEvent, waitFor, act } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { SetupChecklistModal } from '../SetupChecklistModal';
import {
    OPEN_PROFILE_EDITOR_EVENT,
    openSetupChecklist,
} from '../../../utils/syncEvents';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import { loadSetupChecklistInput, SetupChecklistInput } from '../../../utils/setupChecklist';

const mockNavigate = vi.fn();
let mockIsAuthenticated = true;
let mockFolderName: string | null = 'profile_alice';

vi.mock('../../../context/NavigationContext', () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
    }),
}));

vi.mock('../../../context/SessionContext', () => ({
    useSession: () => ({
        isAuthenticated: mockIsAuthenticated,
        folderName: mockFolderName,
    }),
}));

vi.mock('../../../utils/setupChecklist', async () => {
    const actual = await vi.importActual<typeof import('../../../utils/setupChecklist')>(
        '../../../utils/setupChecklist',
    );
    return {
        ...actual,
        loadSetupChecklistInput: vi.fn(),
    };
});

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (
            key: string,
            defaultOrOptions?: string | Record<string, unknown>,
            options?: Record<string, unknown>,
        ) => {
            if (key === 'dashboard.stepsProgress') {
                const opts = (typeof defaultOrOptions === 'object' ? defaultOrOptions : options) || {};
                return `${String(opts.completed ?? 0)} von ${String(opts.total ?? 8)} erledigt`;
            }
            if (typeof defaultOrOptions === 'string') return defaultOrOptions;
            return key;
        },
    }),
}));

const INCOMPLETE_INPUT: SetupChecklistInput = {
    profile: { id: 'did:key:alice' },
    hasBackup: true,
    hasIdentityRecovery: false,
    hasQuickPin: false,
    contactsCount: 0,
    hasRatedContact: false,
    hasVoucher: false,
    syncConnectedCount: 0,
};

const CORE_COMPLETE_INPUT: SetupChecklistInput = {
    profile: {
        id: 'did:key:alice',
        firstName: 'Alice',
        geo: ['48.13:11.58:20'],
    },
    hasBackup: true,
    hasIdentityRecovery: true,
    hasQuickPin: false,
    contactsCount: 1,
    hasRatedContact: true,
    hasVoucher: true,
    syncConnectedCount: 0,
};

const ALL_COMPLETE_INPUT: SetupChecklistInput = {
    ...CORE_COMPLETE_INPUT,
    hasQuickPin: true,
    syncConnectedCount: 1,
};

describe('SetupChecklistModal', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mockIsAuthenticated = true;
        mockFolderName = 'profile_alice';
        vi.mocked(loadSetupChecklistInput).mockResolvedValue(INCOMPLETE_INPUT);
    });

    it('stays closed when unauthenticated and opens on openSetupChecklist() when authenticated', async () => {
        mockIsAuthenticated = false;
        const { rerender } = render(<SetupChecklistModal />);

        act(() => {
            openSetupChecklist();
        });
        expect(screen.queryByTestId('setup-checklist-modal')).not.toBeInTheDocument();
        expect(loadSetupChecklistInput).not.toHaveBeenCalled();

        mockIsAuthenticated = true;
        rerender(<SetupChecklistModal />);

        act(() => {
            openSetupChecklist();
        });

        expect(await screen.findByTestId('setup-checklist-modal')).toBeInTheDocument();
        await waitFor(() => {
            expect(loadSetupChecklistInput).toHaveBeenCalledWith('profile_alice');
        });
        expect(screen.getByTestId('setup-checklist-progress-badge')).toHaveTextContent(
            '1 von 8 erledigt',
        );
        expect(screen.getByTestId('modal-checklist-step-backup')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-recovery')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-profileCard')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-location')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-contact')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-voucher')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-sync')).toBeInTheDocument();
        expect(screen.getByTestId('modal-checklist-step-quickPin')).toBeInTheDocument();
    });

    it('shows core-complete banner at 6/8 and optimal banner at 8/8', async () => {
        vi.mocked(loadSetupChecklistInput).mockResolvedValueOnce(CORE_COMPLETE_INPUT);
        const first = render(<SetupChecklistModal />);

        act(() => {
            openSetupChecklist();
        });
        expect(await screen.findByTestId('setup-checklist-core-done-banner')).toBeInTheDocument();
        expect(screen.queryByTestId('setup-checklist-optimal-banner')).not.toBeInTheDocument();
        first.unmount();

        vi.mocked(loadSetupChecklistInput).mockResolvedValueOnce(ALL_COMPLETE_INPUT);
        render(<SetupChecklistModal />);

        act(() => {
            openSetupChecklist();
        });
        expect(await screen.findByTestId('setup-checklist-optimal-banner')).toBeInTheDocument();
        expect(screen.getByTestId('setup-checklist-progress-badge')).toHaveTextContent(
            '8 von 8 erledigt',
        );
    });

    it('opens global profile editor on profileCard/location click and routes quickPin to settings access section', async () => {
        const profileEditorListener = vi.fn();
        window.addEventListener(OPEN_PROFILE_EDITOR_EVENT, profileEditorListener);
        try {
            render(<SetupChecklistModal />);

            act(() => {
                openSetupChecklist();
            });

            const locationBtn = await screen.findByTestId('modal-checklist-step-location');
            fireEvent.click(locationBtn);

            expect(profileEditorListener).toHaveBeenCalledTimes(1);
            expect(screen.queryByTestId('setup-checklist-modal')).not.toBeInTheDocument();

            act(() => {
                openSetupChecklist();
            });

            const pinBtn = await screen.findByTestId('modal-checklist-step-quickPin');
            fireEvent.click(pinBtn);

            expect(mockNavigate).toHaveBeenCalledWith({
                view: 'settings',
                initialSection: 'access',
            });
            expect(screen.queryByTestId('setup-checklist-modal')).not.toBeInTheDocument();
        } finally {
            window.removeEventListener(OPEN_PROFILE_EDITOR_EVENT, profileEditorListener);
        }
    });

    it('drops stale in-flight fetches across logout/profile switch and refreshes on BACKUP_UPDATED', async () => {
        let resolveProfileA!: (value: SetupChecklistInput) => void;
        vi.mocked(loadSetupChecklistInput)
            .mockImplementationOnce(
                () =>
                    new Promise((resolve) => {
                        resolveProfileA = resolve;
                    }),
            )
            .mockResolvedValueOnce(INCOMPLETE_INPUT)
            .mockResolvedValueOnce(ALL_COMPLETE_INPUT);

        const { rerender } = render(<SetupChecklistModal />);

        // Profile A opens modal and starts slow load
        act(() => {
            openSetupChecklist();
        });
        expect(await screen.findByTestId('setup-checklist-loading')).toBeInTheDocument();

        // Logout before Profile A request resolves
        mockIsAuthenticated = false;
        rerender(<SetupChecklistModal />);
        expect(screen.queryByTestId('setup-checklist-modal')).not.toBeInTheDocument();

        // Resolve Profile A late -> must be ignored
        await act(async () => {
            resolveProfileA(ALL_COMPLETE_INPUT);
        });

        // Login as Profile B and open modal -> must show Profile B's incomplete state (1/8), not Profile A's 8/8
        mockIsAuthenticated = true;
        mockFolderName = 'profile_bob';
        rerender(<SetupChecklistModal />);

        act(() => {
            openSetupChecklist();
        });

        await waitFor(() => {
            expect(screen.getByTestId('setup-checklist-progress-badge')).toHaveTextContent(
                '1 von 8 erledigt',
            );
        });
        expect(screen.queryByTestId('setup-checklist-optimal-banner')).not.toBeInTheDocument();

        // Live refresh via BACKUP_UPDATED event updates modal to 8/8
        act(() => {
            emitAppEvent(APP_EVENTS.BACKUP_UPDATED);
        });

        expect(await screen.findByTestId('setup-checklist-optimal-banner')).toBeInTheDocument();
        expect(screen.getByTestId('setup-checklist-progress-badge')).toHaveTextContent(
            '8 von 8 erledigt',
        );
    });
});
