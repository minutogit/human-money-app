import React, { useState, useEffect, useRef, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import jsQR from 'jsqr';
import { QrCode, Camera, Image as ImageIcon, Clipboard, AlertTriangle } from 'lucide-react';
import { ModalShell } from './ModalShell';
import { Button } from './Button';
import { readFromClipboard } from '../../utils/clipboard';
import { logger } from '../../utils/log';
import { stringifyError } from '../../utils/errorHelper';

interface BarcodeDetectorInstance {
    detect: (image: HTMLVideoElement | ImageBitmap) => Promise<Array<{ rawValue?: string }>>;
}

type BarcodeDetectorConstructor = new (options?: { formats?: string[] }) => BarcodeDetectorInstance;

const MAX_QR_SCAN_DIMENSION = 1024;

function getScaledScanDimensions(srcWidth: number, srcHeight: number): { width: number; height: number } {
    const longest = Math.max(srcWidth, srcHeight);
    if (longest <= MAX_QR_SCAN_DIMENSION || longest <= 0) {
        return { width: srcWidth, height: srcHeight };
    }
    const scale = MAX_QR_SCAN_DIMENSION / longest;
    return {
        width: Math.max(1, Math.round(srcWidth * scale)),
        height: Math.max(1, Math.round(srcHeight * scale)),
    };
}

function decodeCanvasWithJsQr(
    source: CanvasImageSource,
    srcWidth: number,
    srcHeight: number,
    reusedCanvas: HTMLCanvasElement | null,
    inversionAttempts: 'dontInvert' | 'attemptBoth',
): { raw: string | null; canvas: HTMLCanvasElement | null } {
    if (srcWidth <= 0 || srcHeight <= 0 || typeof document === 'undefined') {
        return { raw: null, canvas: reusedCanvas };
    }
    const canvas = reusedCanvas ?? document.createElement('canvas');
    const { width, height } = getScaledScanDimensions(srcWidth, srcHeight);
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    if (!ctx) {
        return { raw: null, canvas };
    }
    ctx.drawImage(source, 0, 0, width, height);
    const imageData = ctx.getImageData(0, 0, width, height);
    const decoded = jsQR(imageData.data, imageData.width, imageData.height, {
        inversionAttempts,
    });
    const raw = decoded?.data?.trim() || null;
    return { raw, canvas };
}

function loadImageElement(file: Blob): Promise<{ img: HTMLImageElement; cleanup: () => void }> {
    return new Promise((resolve, reject) => {
        if (typeof URL === 'undefined' || typeof URL.createObjectURL !== 'function') {
            reject(new Error('Image decoding is unavailable'));
            return;
        }
        const objectUrl = URL.createObjectURL(file);
        const img = document.createElement('img');
        img.onload = () => resolve({ img, cleanup: () => URL.revokeObjectURL(objectUrl) });
        img.onerror = () => {
            URL.revokeObjectURL(objectUrl);
            reject(new Error('Failed to load image'));
        };
        img.src = objectUrl;
    });
}

export interface QrScannerModalProps {
    isOpen: boolean;
    onClose: () => void;
    onScan: (decodedText: string) => void;
    title?: string;
    hint?: string;
}

export const QrScannerModal: React.FC<QrScannerModalProps> = ({
    isOpen,
    onClose,
    onScan,
    title,
    hint,
}) => {
    const { t } = useTranslation();
    const [cameraError, setCameraError] = useState<string | null>(null);
    const [clipboardError, setClipboardError] = useState<string | null>(null);
    const [isScanningFile, setIsScanningFile] = useState(false);

    const videoRef = useRef<HTMLVideoElement | null>(null);
    const streamRef = useRef<MediaStream | null>(null);
    const scanTimerRef = useRef<number | null>(null);
    const fileInputRef = useRef<HTMLInputElement | null>(null);
    const canvasRef = useRef<HTMLCanvasElement | null>(null);

    const hasBarcodeDetector = typeof window !== 'undefined' && 'BarcodeDetector' in window;

    const onScanRef = useRef(onScan);
    const onCloseRef = useRef(onClose);
    useEffect(() => {
        onScanRef.current = onScan;
        onCloseRef.current = onClose;
    }, [onScan, onClose]);

    const stopCamera = useCallback(() => {
        if (scanTimerRef.current) {
            clearTimeout(scanTimerRef.current);
            scanTimerRef.current = null;
        }
        if (streamRef.current) {
            streamRef.current.getTracks().forEach((track) => track.stop());
            streamRef.current = null;
        }
        if (videoRef.current) {
            videoRef.current.srcObject = null;
        }
    }, []);

    useEffect(() => {
        if (!isOpen) {
            stopCamera();
            setCameraError(null);
            setClipboardError(null);
            return;
        }

        if (typeof navigator === 'undefined' || !navigator.mediaDevices?.getUserMedia) {
            setCameraError(t('contacts.cameraNotSupported'));
            return;
        }

        let active = true;
        let detector: BarcodeDetectorInstance | null = null;

        if (hasBarcodeDetector) {
            try {
                const Ctor = (window as unknown as { BarcodeDetector: BarcodeDetectorConstructor }).BarcodeDetector;
                detector = new Ctor({ formats: ['qr_code'] });
            } catch (err) {
                logger.info(`BarcodeDetector unavailable, using jsQR fallback: ${stringifyError(err)}`);
                detector = null;
            }
        }

        const start = async () => {
            try {
                const stream = await navigator.mediaDevices.getUserMedia({
                    video: { facingMode: 'environment' },
                });
                if (!active) {
                    stream.getTracks().forEach((track) => track.stop());
                    return;
                }
                streamRef.current = stream;
                if (videoRef.current) {
                    videoRef.current.srcObject = stream;
                    videoRef.current.play().catch(() => {});
                }

                const scanLoop = async () => {
                    if (!active) return;
                    if (videoRef.current && videoRef.current.readyState >= 2) {
                        try {
                            let raw: string | null = null;
                            if (detector) {
                                const codes = await detector.detect(videoRef.current);
                                raw = codes?.[0]?.rawValue?.trim() || null;
                            } else {
                                const res = decodeCanvasWithJsQr(
                                    videoRef.current,
                                    videoRef.current.videoWidth,
                                    videoRef.current.videoHeight,
                                    canvasRef.current,
                                    'dontInvert',
                                );
                                canvasRef.current = res.canvas;
                                raw = res.raw;
                            }
                            if (raw) {
                                active = false;
                                stopCamera();
                                onScanRef.current(raw);
                                onCloseRef.current();
                                return;
                            }
                        } catch {
                            // Continue frame polling
                        }
                    }
                    if (active) {
                        scanTimerRef.current = window.setTimeout(scanLoop, 250);
                    }
                };
                scanTimerRef.current = window.setTimeout(scanLoop, 350);
            } catch (err) {
                if (!active) return;
                logger.info(`Camera access denied or unavailable: ${stringifyError(err)}`);
                setCameraError(t('contacts.cameraAccessDenied'));
            }
        };

        void start();

        return () => {
            active = false;
            stopCamera();
        };
    }, [isOpen, hasBarcodeDetector, stopCamera, t]);

    const handleImageFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
        const file = e.target.files?.[0];
        e.target.value = '';
        if (!file) return;

        setCameraError(null);
        setClipboardError(null);
        setIsScanningFile(true);
        try {
            let raw: string | null = null;
            if (typeof createImageBitmap === 'function') {
                const bitmap = await createImageBitmap(file);
                try {
                    if (hasBarcodeDetector) {
                        try {
                            const Ctor = (window as unknown as { BarcodeDetector: BarcodeDetectorConstructor }).BarcodeDetector;
                            const detector = new Ctor({ formats: ['qr_code'] });
                            const codes = await detector.detect(bitmap);
                            raw = codes?.[0]?.rawValue?.trim() || null;
                        } catch (err) {
                            logger.info(`BarcodeDetector image scan failed, trying jsQR: ${stringifyError(err)}`);
                            const res = decodeCanvasWithJsQr(
                                bitmap,
                                bitmap.width,
                                bitmap.height,
                                canvasRef.current,
                                'attemptBoth',
                            );
                            canvasRef.current = res.canvas;
                            raw = res.raw;
                        }
                    } else {
                        const res = decodeCanvasWithJsQr(
                            bitmap,
                            bitmap.width,
                            bitmap.height,
                            canvasRef.current,
                            'attemptBoth',
                        );
                        canvasRef.current = res.canvas;
                        raw = res.raw;
                    }
                } finally {
                    bitmap.close();
                }
            } else {
                const { img, cleanup } = await loadImageElement(file);
                try {
                    const res = decodeCanvasWithJsQr(
                        img,
                        img.naturalWidth || img.width,
                        img.naturalHeight || img.height,
                        canvasRef.current,
                        'attemptBoth',
                    );
                    canvasRef.current = res.canvas;
                    raw = res.raw;
                } finally {
                    cleanup();
                }
            }

            if (raw) {
                stopCamera();
                onScan(raw);
                onClose();
                return;
            }
            setCameraError(t('common.qrImageNoCodeFound'));
        } catch (err) {
            logger.info(`QR image scan failed: ${stringifyError(err)}`);
            setCameraError(t('common.qrImageNoCodeFound'));
        } finally {
            setIsScanningFile(false);
        }
    };

    const handlePasteFallback = async () => {
        setClipboardError(null);
        try {
            const { text, error } = await readFromClipboard();
            if (error || !text || !text.trim()) {
                setClipboardError(t('common.qrClipboardEmpty'));
                return;
            }
            stopCamera();
            onScan(text.trim());
            onClose();
        } catch (err) {
            setClipboardError(stringifyError(err));
        }
    };

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="md"
            title={
                <div className="flex items-center gap-2.5">
                    <div className="w-9 h-9 rounded-xl bg-theme-primary/10 text-theme-primary flex items-center justify-center">
                        <QrCode size={18} />
                    </div>
                    <div>
                        <h3 className="text-base font-bold text-theme-secondary">
                            {title || t('common.scanQrCode')}
                        </h3>
                        {hint && <p className="text-xs text-theme-light">{hint}</p>}
                    </div>
                </div>
            }
            footer={
                <div className="flex items-center justify-end w-full">
                    <Button type="button" variant="secondary" size="sm" onClick={onClose}>
                        {t('common.close')}
                    </Button>
                </div>
            }
        >
            <div data-testid="qr-scanner-view" className="space-y-4">
                {cameraError ? (
                    <div
                        data-testid="qr-scanner-camera-error"
                        className="p-4 rounded-2xl border border-amber-200 bg-amber-50/80 text-amber-900 text-xs flex items-start gap-2.5"
                    >
                        <AlertTriangle size={16} className="text-amber-600 shrink-0 mt-0.5" />
                        <div className="space-y-1">
                            <p className="font-bold">{cameraError}</p>
                            <p className="text-[11px] opacity-85">{t('common.qrFallbackHint')}</p>
                        </div>
                    </div>
                ) : (
                    <div
                        data-testid="qr-scanner-viewport"
                        className="relative rounded-2xl overflow-hidden bg-slate-950 aspect-square w-full max-w-[320px] mx-auto flex items-center justify-center border border-theme-subtle"
                    >
                        <video
                            ref={videoRef}
                            playsInline
                            muted
                            className="w-full h-full object-cover"
                        />
                        <div className="pointer-events-none absolute inset-6 border-2 border-white/50 rounded-2xl" />
                        <div className="absolute bottom-2.5 left-1/2 -translate-x-1/2 max-w-[calc(100%-1.5rem)] px-3 py-1 rounded-full bg-black/60 text-white text-[11px] font-medium flex items-center gap-1.5">
                            <Camera size={12} className="shrink-0" />
                            <span className="truncate">{t('common.qrPointCameraHint')}</span>
                        </div>
                    </div>
                )}

                {clipboardError && (
                    <p className="text-xs font-semibold text-rose-600">{clipboardError}</p>
                )}

                <div className="flex flex-wrap gap-2">
                    <input
                        ref={fileInputRef}
                        type="file"
                        accept="image/*"
                        onChange={handleImageFileChange}
                        className="hidden"
                    />
                    <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={isScanningFile}
                        onClick={() => fileInputRef.current?.click()}
                        data-testid="qr-scanner-image-btn"
                        className="flex-1 gap-1.5 text-xs"
                    >
                        <ImageIcon size={14} />
                        <span>{t('common.qrChooseImageBtn')}</span>
                    </Button>
                    <Button
                        type="button"
                        variant={cameraError ? 'primary' : 'outline'}
                        size="sm"
                        onClick={handlePasteFallback}
                        data-testid="qr-scanner-paste-btn"
                        className="flex-1 gap-1.5 text-xs"
                    >
                        <Clipboard size={14} />
                        <span>{t('common.qrPasteClipboardBtn')}</span>
                    </Button>
                </div>
            </div>
        </ModalShell>
    );
};
