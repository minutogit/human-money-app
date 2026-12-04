import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import { SyncShareModal } from '../SyncShareModal';

const { encodeTextQrSvgMock } = vi.hoisted(() => ({
    encodeTextQrSvgMock: vi.fn(),
}));

vi.mock('react-i18next', () => ({
    useTranslation: () => ({
        t: (_key: string, opts?: string | { defaultValue?: string }) =>
            typeof opts === 'string' ? opts : opts?.defaultValue ?? _key,
    }),
}));

vi.mock('../../../../services/profileService', () => ({
    profileService: {
        encodeTextQrSvg: encodeTextQrSvgMock,
    },
}));

describe('SyncShareModal', () => {
    beforeEach(() => {
        encodeTextQrSvgMock.mockReset();
        encodeTextQrSvgMock.mockResolvedValue('<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>');
    });

    it('renders short sync URL, humoco://sync link, QR SVG, and trust-circle framing', async () => {
        render(
            <SyncShareModal
                isOpen={true}
                onClose={vi.fn()}
                syncUrl="https://friends.example.org/sync.php"
                isTrustCircle={true}
            />,
        );

        expect(screen.getByTestId('sync-share-short-url')).toHaveTextContent('https://friends.example.org');
        expect(screen.getByTestId('sync-share-deep-link')).toHaveTextContent(
            'humoco://sync?url=https%3A%2F%2Ffriends.example.org',
        );
        expect(screen.getByTestId('sync-share-context-notice')).toHaveTextContent('Vertrauenskreis');

        await waitFor(() => {
            expect(encodeTextQrSvgMock).toHaveBeenCalledWith(
                'humoco://sync?url=https%3A%2F%2Ffriends.example.org',
            );
            expect(screen.getByTestId('sync-share-qr').querySelector('svg')).not.toBeNull();
        });
    });

    it('renders public framing when sharing a public sync endpoint', () => {
        render(
            <SyncShareModal
                isOpen={true}
                onClose={vi.fn()}
                syncUrl="https://public.example.org/sync.php"
                isTrustCircle={false}
            />,
        );

        expect(screen.getByTestId('sync-share-context-notice')).toHaveTextContent('Öffentlich erreichbarer Sync-Dienst');
    });
});
