import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { save } from '@tauri-apps/plugin-dialog';
import { writeFile } from '@tauri-apps/plugin-fs';
import { EmergencyKitModal } from '../EmergencyKitModal';
import { recoveryService } from '../../../services/recoveryService';

vi.mock('@tauri-apps/plugin-dialog', () => ({
    save: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
    writeFile: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../services/recoveryService', () => ({
    recoveryService: {
        exportProfileMnemonic: vi.fn(),
        confirmEmergencySheetSaved: vi.fn(),
    },
}));

describe('EmergencyKitModal Component', () => {
    const mockOnClose = vi.fn();
    const mockOnSuccess = vi.fn();

    const mockKitData = {
        phrase: 'apple banana cherry date elderberry fig grape honey iris jasmine kiwi lemon',
        languageCode: 0,
        userPrefix: 'al1',
        hasBip39Passphrase: false,
        kitUri: 'humoco://kit?did=did:key:z6Mku&words=12',
        qrSvg: '<svg viewBox="0 0 10 10"><rect width="99" height="99"/></svg>',
        syncUrls: ['https://sync1.humoco.org'],
        guardianNames: ['Alice', 'Bob'],
    };

    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(writeFile).mockResolvedValue(undefined);
    });

    it('unlocks with password and displays emergency sheet with 12 words', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);

        const { baseElement } = render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );

        expect(screen.getByText(/Print a 1-page emergency sheet/i)).toBeInTheDocument();

        const passwordInput = screen.getByPlaceholderText(/Password|Passwort/i);
        fireEvent.change(passwordInput, { target: { value: 'CorrectPassword123' } });

        const unlockBtn = screen.getByTestId('unlock-emergency-kit-btn');
        fireEvent.click(unlockBtn);

        await waitFor(() => {
            expect(recoveryService.exportProfileMnemonic).toHaveBeenCalledWith('CorrectPassword123');
            expect(screen.getByText('apple')).toBeInTheDocument();
            expect(screen.getByText('banana')).toBeInTheDocument();
            expect(screen.getByText('lemon')).toBeInTheDocument();
            expect(baseElement.querySelector('#emergency-sheet-printable svg rect[width="99"]')).not.toBeNull();
        });
    });

    it('confirms control word and finishes emergency sheet setup', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(recoveryService.confirmEmergencySheetSaved).mockResolvedValue({
            confirmedAt: Date.now() / 1000,
            backupSyncResult: null,
        });
        const randomSpy = vi.spyOn(Math, 'random').mockReturnValue(0.25);

        try {
            render(
                <EmergencyKitModal
                    isOpen={true}
                    onClose={mockOnClose}
                    onSuccess={mockOnSuccess}
                />
            );

            const passwordInput = screen.getByPlaceholderText(/Password|Passwort/i);
            fireEvent.change(passwordInput, { target: { value: 'CorrectPassword123' } });

            fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

            await screen.findByText('apple');

            // Go to confirmation step
            fireEvent.click(screen.getByTestId('proceed-confirm-sheet-btn'));

            // Word 4 is 'date' (0.25 * 12 + 1 = 4)
            expect(
                screen.getByText('To confirm, enter word #4 from your printout or handwritten note:')
            ).toBeInTheDocument();

            const controlInput = await screen.findByTestId('control-word-input');
            fireEvent.change(controlInput, { target: { value: '  date  ' } });

            fireEvent.click(screen.getByTestId('submit-confirm-word-btn'));

            await waitFor(() => {
                expect(recoveryService.confirmEmergencySheetSaved).toHaveBeenCalledWith(
                    'CorrectPassword123',
                    4,
                    'date'
                );
                expect(
                    screen.getByText('Emergency sheet successfully confirmed and status updated!')
                ).toBeInTheDocument();
                expect(mockOnSuccess).toHaveBeenCalledTimes(1);
            });
        } finally {
            randomSpy.mockRestore();
        }
    });

    it('supports 24-word profiles dynamically in display and control-word index bounds', async () => {
        const phrase24 =
            'apple banana cherry date elderberry fig grape honey iris jasmine kiwi lemon mango nut olive peach quince raspberry strawberry tangerine umbrella violet watermelon xylem';
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue({
            phrase: phrase24,
            languageCode: 0,
            userPrefix: 'al1',
            hasBip39Passphrase: true,
            kitUri: 'humoco://kit?v=1&words=24',
            qrSvg: '<svg></svg>',
            syncUrls: [],
            guardianNames: [],
        });
        vi.mocked(recoveryService.confirmEmergencySheetSaved).mockResolvedValue({
            confirmedAt: Date.now() / 1000,
            backupSyncResult: null,
        });
        const randomSpy = vi.spyOn(Math, 'random').mockReturnValue(0.99);

        try {
            render(
                <EmergencyKitModal
                    isOpen={true}
                    onClose={mockOnClose}
                    onSuccess={mockOnSuccess}
                />
            );

            fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
                target: { value: 'CorrectPassword123' },
            });
            fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

            await waitFor(() => {
                expect(screen.getByText('24 recovery words')).toBeInTheDocument();
                expect(screen.getByText('xylem')).toBeInTheDocument();
            });

            fireEvent.click(screen.getByTestId('proceed-confirm-sheet-btn'));

            expect(
                screen.getByText('To confirm, enter word #24 from your printout or handwritten note:')
            ).toBeInTheDocument();

            const controlInput = await screen.findByTestId('control-word-input');
            fireEvent.change(controlInput, { target: { value: 'xylem' } });
            fireEvent.click(screen.getByTestId('submit-confirm-word-btn'));

            await waitFor(() => {
                expect(recoveryService.confirmEmergencySheetSaved).toHaveBeenCalledWith(
                    'CorrectPassword123',
                    24,
                    'xylem'
                );
                expect(mockOnSuccess).toHaveBeenCalledTimes(1);
            });
        } finally {
            randomSpy.mockRestore();
        }
    });

    it('exports localized HTML via saveBytesToFile without hardcoded German strings', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(save).mockResolvedValue('/tmp/emergency-kit.html');

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByRole('button', { name: /Save as offline HTML|Als Offline-HTML speichern/i }));

        await waitFor(() => {
            expect(save).toHaveBeenCalledWith(
                expect.objectContaining({
                    defaultPath: expect.stringMatching(/^humoco-emergency-kit-\d+\.html$/),
                    filters: [{ name: 'HTML', extensions: ['html'] }],
                })
            );
            expect(writeFile).toHaveBeenCalledTimes(1);
        });

        const [savedPath, savedBytes] = vi.mocked(writeFile).mock.calls[0];
        expect(savedPath).toBe('/tmp/emergency-kit.html');
        if (!ArrayBuffer.isView(savedBytes)) {
            throw new Error('Expected byte view passed to writeFile');
        }
        const html = new TextDecoder().decode(savedBytes);
        expect(html).toContain('lang="en"');
        expect(html).toContain('HuMoCo Profile Recovery (Emergency Kit)');
        expect(html).toContain('<svg');
        expect(html).not.toContain('Wiederherstellungswörter');
        expect(html).not.toContain('Anleitung für den Ernstfall');
    });

    it('sanitizes/rejects unsafe SVG markup in both modal preview and downloaded HTML export', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue({
            ...mockKitData,
            qrSvg: '<svg onload="alert(1)"><script>alert(1)</script><rect width="99" height="99"/></svg>',
        });
        vi.mocked(save).mockResolvedValue('content://com.android.externalstorage.documents/document/77');

        const { baseElement } = render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });

        expect(baseElement.querySelector('script')).toBeNull();
        expect(baseElement.innerHTML).not.toContain('onload=');
        expect(baseElement.querySelector('#emergency-sheet-printable rect[width="99"]')).toBeNull();

        fireEvent.click(screen.getByRole('button', { name: /Save as offline HTML|Als Offline-HTML speichern/i }));
        await waitFor(() => {
            expect(writeFile).toHaveBeenCalledTimes(1);
        });
        const [savedPath, savedBytes] = vi.mocked(writeFile).mock.calls[0];
        expect(savedPath).toBe('content://com.android.externalstorage.documents/document/77');
        if (!ArrayBuffer.isView(savedBytes)) {
            throw new Error('Expected byte view passed to writeFile');
        }
        const html = new TextDecoder().decode(savedBytes);
        expect(html).not.toContain('<script');
        expect(html).not.toContain('onload=');
        expect(html).not.toContain('width="99"');
    });

    it('does not write file or show an error when HTML save dialog is cancelled', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(save).mockResolvedValue(null);

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByRole('button', { name: /Save as offline HTML|Als Offline-HTML speichern/i }));

        await waitFor(() => {
            expect(save).toHaveBeenCalledTimes(1);
        });
        expect(writeFile).not.toHaveBeenCalled();
        expect(screen.queryByRole('alert')).toBeNull();
    });

    it('shows error banner when HTML export writeFile rejects', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(save).mockResolvedValue('/tmp/emergency-kit.html');
        vi.mocked(writeFile).mockRejectedValue(new Error('Permission denied'));

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByRole('button', { name: /Save as offline HTML|Als Offline-HTML speichern/i }));

        await waitFor(() => {
            expect(screen.getByText(/Permission denied/i)).toBeInTheDocument();
        });
    });

    it('ignores stale HTML export rejection after modal is closed and reopened', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(save).mockResolvedValue('/tmp/emergency-kit.html');
        let rejectWrite!: (err: Error) => void;
        vi.mocked(writeFile).mockImplementation(
            () =>
                new Promise<void>((_resolve, reject) => {
                    rejectWrite = reject;
                }),
        );

        const { rerender } = render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByRole('button', { name: /Save as offline HTML|Als Offline-HTML speichern/i }));
        await waitFor(() => {
            expect(writeFile).toHaveBeenCalledTimes(1);
        });

        rerender(
            <EmergencyKitModal
                isOpen={false}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );
        rerender(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );

        rejectWrite(new Error('Stale write error'));
        await waitFor(() => {
            expect(screen.getByTestId('unlock-emergency-kit-btn')).toBeInTheDocument();
        });
        expect(screen.queryByText(/Stale write error/i)).toBeNull();
    });

    it('shows not-retained warning without advancing to sheet when exportProfileMnemonic returns null', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(null);

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );

        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(
                screen.getByText(
                    'For this profile, it was specified at creation that the recovery phrase would not be stored on the device. An emergency sheet cannot be exported later.'
                )
            ).toBeInTheDocument();
        });

        expect(screen.queryByTestId('proceed-confirm-sheet-btn')).toBeNull();
        expect(recoveryService.confirmEmergencySheetSaved).not.toHaveBeenCalled();
        expect(mockOnSuccess).not.toHaveBeenCalled();
    });

    it('displays unlock error and stays on password step when exportProfileMnemonic rejects', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockRejectedValue(
            new Error('Invalid password')
        );

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );

        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'WrongPass' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('Invalid password')).toBeInTheDocument();
        });

        expect(screen.getByTestId('unlock-emergency-kit-btn')).toBeInTheDocument();
        expect(screen.queryByTestId('proceed-confirm-sheet-btn')).toBeNull();
        expect(mockOnSuccess).not.toHaveBeenCalled();
    });

    it('displays error and keeps modal on confirm_word step without calling onSuccess when control word verification fails', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValue(mockKitData);
        vi.mocked(recoveryService.confirmEmergencySheetSaved).mockRejectedValue(
            new Error('Control word does not match')
        );
        const randomSpy = vi.spyOn(Math, 'random').mockReturnValue(0.25);

        try {
            render(
                <EmergencyKitModal
                    isOpen={true}
                    onClose={mockOnClose}
                    onSuccess={mockOnSuccess}
                />
            );

            fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
                target: { value: 'CorrectPassword123' },
            });
            fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));
            await screen.findByText('apple');

            fireEvent.click(screen.getByTestId('proceed-confirm-sheet-btn'));
            fireEvent.change(await screen.findByTestId('control-word-input'), {
                target: { value: 'wrongword' },
            });
            fireEvent.click(screen.getByTestId('submit-confirm-word-btn'));

            await waitFor(() => {
                expect(recoveryService.confirmEmergencySheetSaved).toHaveBeenCalledWith(
                    'CorrectPassword123',
                    4,
                    'wrongword'
                );
                expect(screen.getByText('Control word does not match')).toBeInTheDocument();
            });

            expect(screen.getByTestId('control-word-input')).toBeInTheDocument();
            expect(
                screen.queryByText('Emergency sheet successfully confirmed and status updated!')
            ).toBeNull();
            expect(mockOnSuccess).not.toHaveBeenCalled();
        } finally {
            randomSpy.mockRestore();
        }
    });

    it('renders dynamic 13th vs 25th passphrase ordinal, full untruncated sync URLs, red alert, and instructions in printable sheet', async () => {
        const longUrl = 'https://very-long-community-sync-node.example.org/custom/subpath/humoco-sync';
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValueOnce({
            ...mockKitData,
            hasBip39Passphrase: true,
            syncUrls: [longUrl],
        });

        const { baseElement, unmount } = render(
            <EmergencyKitModal isOpen={true} onClose={mockOnClose} onSuccess={mockOnSuccess} />
        );

        fireEvent.change(screen.getByPlaceholderText(/profil-passwort|profile password|password|passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        const printable = await waitFor(() => {
            const el = baseElement.querySelector('#emergency-sheet-printable');
            expect(el).not.toBeNull();
            expect(el!.textContent).toContain('13th passphrase word');
            return el!;
        });
        expect(printable.textContent).not.toContain('25th passphrase word');
        expect(printable.textContent).toContain('KEEP IN A FOLDER LIKE CASH');
        expect(printable.textContent).toContain('Instructions for Emergencies');

        const urlItem = screen.getByText(longUrl);
        expect(urlItem).toHaveClass('break-all');
        expect(urlItem).not.toHaveClass('truncate');

        unmount();

        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValueOnce({
            ...mockKitData,
            phrase:
                'apple banana cherry date elderberry fig grape honey iris jasmine kiwi lemon mango nut olive peach quince raspberry strawberry tangerine umbrella violet watermelon xylem',
            hasBip39Passphrase: true,
            syncUrls: [longUrl],
        });

        const { baseElement: base2 } = render(
            <EmergencyKitModal isOpen={true} onClose={mockOnClose} onSuccess={mockOnSuccess} />
        );
        fireEvent.change(screen.getByPlaceholderText(/profil-passwort|profile password|password|passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            const el = base2.querySelector('#emergency-sheet-printable');
            expect(el).not.toBeNull();
            expect(el!.textContent).toContain('25th passphrase word');
        });
    });

    it('renders clean omitted-QR notice when backend returns qrSvg: null', async () => {
        vi.mocked(recoveryService.exportProfileMnemonic).mockResolvedValueOnce({
            ...mockKitData,
            qrSvg: null,
        });

        render(
            <EmergencyKitModal
                isOpen={true}
                onClose={mockOnClose}
                onSuccess={mockOnSuccess}
            />
        );

        fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
            target: { value: 'CorrectPassword123' },
        });
        fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

        await waitFor(() => {
            expect(screen.getByText('apple')).toBeInTheDocument();
        });
        expect(screen.getByTestId('emergency-kit-qr-omitted')).toBeInTheDocument();
        expect(screen.getByTestId('emergency-kit-qr-omitted')).toHaveTextContent(
            /850 bytes|850 Bytes/i
        );
    });

    it('hides the unsupported print button on Android while keeping HTML download available', async () => {
        const originalUaDescriptor = Object.getOwnPropertyDescriptor(navigator, 'userAgent');
        Object.defineProperty(navigator, 'userAgent', {
            configurable: true,
            get: () => 'Mozilla/5.0 (Linux; Android 15; Pixel 8) AppleWebKit/537.36 Mobile Safari/537.36',
        });

        try {
            render(
                <EmergencyKitModal
                    isOpen={true}
                    onClose={mockOnClose}
                    onSuccess={mockOnSuccess}
                />
            );

            expect(screen.getByText(/Save a 1-page offline emergency sheet/i)).toBeInTheDocument();

            fireEvent.change(screen.getByPlaceholderText(/Password|Passwort/i), {
                target: { value: 'CorrectPassword123' },
            });
            fireEvent.click(screen.getByTestId('unlock-emergency-kit-btn'));

            await waitFor(() => {
                expect(screen.getByText('apple')).toBeInTheDocument();
            });

            expect(screen.queryByRole('button', { name: /Print emergency sheet/i })).not.toBeInTheDocument();
            expect(screen.getByRole('button', { name: /Save as offline HTML/i })).toBeInTheDocument();
        } finally {
            if (originalUaDescriptor) {
                Object.defineProperty(navigator, 'userAgent', originalUaDescriptor);
            }
        }
    });
});
