import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import jsQR from 'jsqr';
import { QrScannerModal } from '../QrScannerModal';
import { readFromClipboard } from '../../../utils/clipboard';
import enJson from '../../../locales/en.json';

const en = enJson as Record<string, string>;

vi.mock('jsqr', () => ({
    default: vi.fn(),
}));

vi.mock('../../../utils/clipboard', () => ({
    readFromClipboard: vi.fn(),
}));

vi.mock('../../../utils/log', () => ({
    logger: {
        info: vi.fn(),
        warn: vi.fn(),
        error: vi.fn(),
    },
}));

describe('QrScannerModal', () => {
    const onClose = vi.fn();
    const onScan = vi.fn();

    beforeEach(() => {
        vi.clearAllMocks();
        delete (window as unknown as { BarcodeDetector?: unknown }).BarcodeDetector;
    });

    it('keeps image QR scanning and clipboard paste available when BarcodeDetector and camera are absent', async () => {
        vi.mocked(readFromClipboard).mockResolvedValue({
            text: '  humoco://kit?v=1&ent=abcd  ',
            error: false,
        });

        render(<QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />);

        expect(screen.getByTestId('qr-scanner-camera-error')).toBeInTheDocument();
        expect(screen.getByTestId('qr-scanner-image-btn')).toBeInTheDocument();

        fireEvent.click(screen.getByTestId('qr-scanner-paste-btn'));

        await waitFor(() => {
            expect(onScan).toHaveBeenCalledWith('humoco://kit?v=1&ent=abcd');
            expect(onClose).toHaveBeenCalled();
        });
    });

    it('shows inline error if clipboard fallback is empty', async () => {
        vi.mocked(readFromClipboard).mockResolvedValue({ text: '   ', error: false });

        render(<QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />);

        fireEvent.click(screen.getByTestId('qr-scanner-paste-btn'));

        await waitFor(() => {
            expect(screen.getByText(en['common.qrClipboardEmpty'])).toBeInTheDocument();
        });
        expect(onScan).not.toHaveBeenCalled();
        expect(onClose).not.toHaveBeenCalled();
    });

    it('renders nothing when closed, surfaces clipboard errors, and scans or rejects QR images while closing bitmaps', async () => {
        const { rerender, unmount } = render(
            <QrScannerModal isOpen={false} onClose={onClose} onScan={onScan} />
        );
        expect(screen.queryByRole('dialog')).toBeNull();

        vi.mocked(readFromClipboard).mockResolvedValueOnce({ text: '', error: true });
        rerender(<QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />);

        fireEvent.click(screen.getByTestId('qr-scanner-paste-btn'));
        await waitFor(() => {
            expect(screen.getByText(en['common.qrClipboardEmpty'])).toBeInTheDocument();
        });

        vi.mocked(readFromClipboard).mockRejectedValueOnce(new Error('clipboard crashed'));
        fireEvent.click(screen.getByTestId('qr-scanner-paste-btn'));
        await waitFor(() => {
            expect(screen.getByText('clipboard crashed')).toBeInTheDocument();
        });

        fireEvent.click(screen.getByRole('button', { name: en['common.close'] }));
        expect(onClose).toHaveBeenCalledTimes(1);
        onClose.mockClear();
        unmount();

        const winWithDetector = window as unknown as {
            BarcodeDetector?: new (opts?: { formats?: string[] }) => {
                detect: (img: unknown) => Promise<Array<{ rawValue?: string }>>;
            };
        };
        const globalWithBitmap = globalThis as unknown as {
            createImageBitmap?: (file: Blob) => Promise<{ close: () => void }>;
        };
        const prevDetector = winWithDetector.BarcodeDetector;
        const prevBitmap = globalWithBitmap.createImageBitmap;
        const bitmapClose = vi.fn();
        const detectSpy = vi.fn();

        winWithDetector.BarcodeDetector = class MockBarcodeDetector {
            detect(img: unknown) {
                return detectSpy(img);
            }
        };
        globalWithBitmap.createImageBitmap = vi.fn().mockResolvedValue({ close: bitmapClose });

        try {
            render(
                <QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />
            );
            expect(screen.getByTestId('qr-scanner-image-btn')).toBeInTheDocument();

            const fileInput = document.body.querySelector('input[type="file"]') as HTMLInputElement | null;
            expect(fileInput).not.toBeNull();

            detectSpy.mockResolvedValueOnce([]);
            const emptyQrFile = new File(['png'], 'empty.png', { type: 'image/png' });
            fireEvent.change(fileInput as HTMLInputElement, { target: { files: [emptyQrFile] } });

            await waitFor(() => {
                expect(screen.getByText(en['common.qrImageNoCodeFound'])).toBeInTheDocument();
            });
            expect(bitmapClose).toHaveBeenCalledTimes(1);
            expect(onScan).not.toHaveBeenCalled();

            detectSpy.mockResolvedValueOnce([{ rawValue: '  humoco://pay?to=did:key:zAlice  ' }]);
            const validQrFile = new File(['png'], 'valid.png', { type: 'image/png' });
            fireEvent.change(fileInput as HTMLInputElement, { target: { files: [validQrFile] } });

            await waitFor(() => {
                expect(onScan).toHaveBeenCalledWith('humoco://pay?to=did:key:zAlice');
                expect(onClose).toHaveBeenCalledTimes(1);
            });
            expect(bitmapClose).toHaveBeenCalledTimes(2);
        } finally {
            if (prevDetector === undefined) {
                delete winWithDetector.BarcodeDetector;
            } else {
                winWithDetector.BarcodeDetector = prevDetector;
            }
            if (prevBitmap === undefined) {
                delete globalWithBitmap.createImageBitmap;
            } else {
                globalWithBitmap.createImageBitmap = prevBitmap;
            }
        }
    });

    it('falls back to jsQR for image decoding when BarcodeDetector is absent and closes bitmap', async () => {
        const globalWithBitmap = globalThis as unknown as {
            createImageBitmap?: (file: Blob) => Promise<{
                width: number;
                height: number;
                close: () => void;
            }>;
        };
        const prevBitmap = globalWithBitmap.createImageBitmap;
        const bitmapClose = vi.fn();
        globalWithBitmap.createImageBitmap = vi.fn().mockResolvedValue({
            width: 32,
            height: 32,
            close: bitmapClose,
        });

        const drawImage = vi.fn();
        const getImageData = vi.fn(() => ({
            data: new Uint8ClampedArray(32 * 32 * 4),
            width: 32,
            height: 32,
        }));
        const getContextSpy = vi
            .spyOn(HTMLCanvasElement.prototype, 'getContext')
            .mockImplementation(() => ({
                drawImage,
                getImageData,
            }) as unknown as CanvasRenderingContext2D);

        try {
            render(<QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />);

            const fileInput = document.body.querySelector('input[type="file"]') as HTMLInputElement | null;
            expect(fileInput).not.toBeNull();

            vi.mocked(jsQR).mockReturnValueOnce(null);
            fireEvent.change(fileInput as HTMLInputElement, {
                target: { files: [new File(['png'], 'empty.png', { type: 'image/png' })] },
            });
            await waitFor(() => {
                expect(screen.getByText(en['common.qrImageNoCodeFound'])).toBeInTheDocument();
            });
            expect(bitmapClose).toHaveBeenCalledTimes(1);
            expect(onScan).not.toHaveBeenCalled();

            vi.mocked(jsQR).mockReturnValueOnce({
                data: '  humoco://contact?did=did:key:zBob  ',
                binaryData: [],
                chunks: [],
                version: 1,
                location: {
                    topRightCorner: { x: 0, y: 0 },
                    topLeftCorner: { x: 0, y: 0 },
                    bottomRightCorner: { x: 0, y: 0 },
                    bottomLeftCorner: { x: 0, y: 0 },
                    topRightFinderPattern: { x: 0, y: 0 },
                    topLeftFinderPattern: { x: 0, y: 0 },
                    bottomLeftFinderPattern: { x: 0, y: 0 },
                },
            });
            fireEvent.change(fileInput as HTMLInputElement, {
                target: { files: [new File(['png'], 'qr.png', { type: 'image/png' })] },
            });
            await waitFor(() => {
                expect(onScan).toHaveBeenCalledWith('humoco://contact?did=did:key:zBob');
                expect(onClose).toHaveBeenCalledTimes(1);
            });
            expect(jsQR).toHaveBeenLastCalledWith(
                expect.any(Uint8ClampedArray),
                32,
                32,
                { inversionAttempts: 'attemptBoth' },
            );
            expect(bitmapClose).toHaveBeenCalledTimes(2);
        } finally {
            getContextSpy.mockRestore();
            if (prevBitmap === undefined) {
                delete globalWithBitmap.createImageBitmap;
            } else {
                globalWithBitmap.createImageBitmap = prevBitmap;
            }
        }
    });

    it('renders a square camera viewport instead of a squashed 16:9 box', async () => {
        const stopTrack = vi.fn();
        const stream = { getTracks: () => [{ stop: stopTrack }] } as unknown as MediaStream;
        const getUserMedia = vi.fn().mockResolvedValue(stream);
        const origMediaDevices = Object.getOwnPropertyDescriptor(navigator, 'mediaDevices');
        const origPlay = HTMLMediaElement.prototype.play;
        HTMLMediaElement.prototype.play = vi.fn().mockResolvedValue(undefined);
        Object.defineProperty(navigator, 'mediaDevices', {
            configurable: true,
            value: { getUserMedia },
        });
        try {
            const { unmount } = render(
                <QrScannerModal isOpen={true} onClose={onClose} onScan={onScan} />
            );
            const viewport = await screen.findByTestId('qr-scanner-viewport');
            expect(viewport).toHaveClass('aspect-square');
            expect(viewport).not.toHaveClass('aspect-video');
            await waitFor(() => {
                expect(getUserMedia).toHaveBeenCalled();
            });
            unmount();
            expect(stopTrack).toHaveBeenCalledTimes(1);
        } finally {
            HTMLMediaElement.prototype.play = origPlay;
            if (origMediaDevices) {
                Object.defineProperty(navigator, 'mediaDevices', origMediaDevices);
            } else {
                delete (navigator as unknown as { mediaDevices?: unknown }).mediaDevices;
            }
        }
    });
});
