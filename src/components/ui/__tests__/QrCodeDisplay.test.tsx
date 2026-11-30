import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { QrCodeDisplay } from '../QrCodeDisplay';

const SAMPLE_SVG = '<svg viewBox="0 0 21 21" xmlns="http://www.w3.org/2000/svg"><rect width="21" height="21" fill="#ffffff"/><path d="M1 1h7v7h-7z" fill="#000000"/></svg>';

describe('QrCodeDisplay', () => {
    it('defaults to 256px and opens/closes zoom overlay on click and Escape', () => {
        render(<QrCodeDisplay svg={SAMPLE_SVG} qrTestId="qr-box" ariaLabel="Test QR" />);

        const qrBox = screen.getByTestId('qr-box');
        expect(qrBox).toHaveStyle({ width: '256px', height: '256px' });
        expect(screen.queryByTestId('qr-zoom-overlay')).not.toBeInTheDocument();

        fireEvent.click(qrBox);
        expect(screen.getByTestId('qr-zoom-overlay')).toBeInTheDocument();

        fireEvent.keyDown(window, { key: 'Escape' });
        expect(screen.queryByTestId('qr-zoom-overlay')).not.toBeInTheDocument();

        // Re-open via click and close via overlay backdrop click
        fireEvent.click(qrBox);
        const overlay = screen.getByTestId('qr-zoom-overlay');
        fireEvent.click(overlay);
        expect(screen.queryByTestId('qr-zoom-overlay')).not.toBeInTheDocument();
    });

    it('renders clean fallback message without opening zoom when svg is null', () => {
        render(<QrCodeDisplay svg={null} qrTestId="qr-box-null" ariaLabel="Oversized QR" />);

        const qrBox = screen.getByTestId('qr-box-null');
        expect(qrBox.querySelector('path[d="M1 1h7v7h-7z"]')).toBeNull();
        expect(qrBox.getAttribute('role')).toBeNull();
        expect(qrBox).toHaveTextContent(/Data is too large|zu groß für einen/i);

        fireEvent.click(qrBox);
        expect(screen.queryByTestId('qr-zoom-overlay')).not.toBeInTheDocument();
    });
});
