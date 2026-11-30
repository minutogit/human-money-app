import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { ReceivePaymentRequestCard } from '../ReceivePaymentRequestCard';
import { contactService } from '../../../../services/contactService';
import { postService } from '../../../../services/postService';
import { profileService } from '../../../../services/profileService';
import type { Contact, PublicProfile, VoucherStandardInfo } from '../../../../types';

vi.mock('../../../../services/profileService', () => ({
    profileService: {
        encodeTextQrSvg: vi.fn().mockResolvedValue('<svg />'),
    },
}));

vi.mock('../../../../services/contactService', () => ({
    contactService: {
        getContacts: vi.fn(),
    },
}));

vi.mock('../../../../services/postService', () => ({
    postService: {
        sendPaymentRequestViaPost: vi.fn().mockResolvedValue({ uploadedTo: 1 }),
    },
}));

describe('ReceivePaymentRequestCard', () => {
    const standards: VoucherStandardInfo[] = [
        {
            id: 'std-1',
            displayName: 'Minuto',
            content: `
[immutable.identity]
uuid = "11111111-1111-1111-1111-111111111111"
name = "Minuto"
issuer_id = "did:key:zIssuer"

[immutable.blueprint]
unit = "Minuto"
collateral_type = "personal_guarantee"

[immutable.features]
allow_partial_transfers = true
balances_are_summable = true
test_only = false
amount_decimal_places = 2
privacy_mode = "flexible"
allowed_t_types = ["init", "transfer"]
`,
        },
    ];

    const contacts: Contact[] = [
        {
            did: 'did:key:zUnknownLevel0',
            profile: { id: 'did:key:zUnknownLevel0', firstName: 'Nora', lastName: 'Level0' },
            trustLevel: 0,
            addedAt: '2026-01-01T00:00:00Z',
            syncs: [],
            tags: [],
        },
        {
            did: 'did:key:zTrustedLevel1',
            profile: { id: 'did:key:zTrustedLevel1', firstName: 'Tim', lastName: 'Level1' },
            trustLevel: 1,
            addedAt: '2026-01-01T00:00:00Z',
            syncs: [],
            tags: [],
        },
    ];

    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(contactService.getContacts).mockResolvedValue(contacts);
    });

    it('enforces hard "Kein Ort" lock: never emits &geo= even when profile.coordinates exists', async () => {
        const profileWithCoordsNoGeo: PublicProfile = {
            id: 'did:key:zMe',
            firstName: 'Max',
            lastName: 'Digital',
            coordinates: '48.14, 11.58',
            geo: [],
        };

        render(
            <ReceivePaymentRequestCard
                ownUserId="did:key:zMe"
                ownProfile={profileWithCoordsNoGeo}
                voucherStandards={standards}
                onCopyError={vi.fn()}
            />,
        );

        expect(screen.queryByTestId('payment-request-include-geo-checkbox')).not.toBeInTheDocument();

        await waitFor(() => {
            expect(profileService.encodeTextQrSvg).toHaveBeenCalled();
        });
        const qrUris = vi.mocked(profileService.encodeTextQrSvg).mock.calls.map((c) => c[0]);
        for (const uri of qrUris) {
            expect(uri).not.toContain('geo=');
        }
    });

    it('includes &geo= only when profile.geo is set and checkbox is enabled, and clears when unchecked', async () => {
        const profileWithGeo: PublicProfile = {
            id: 'did:key:zMe',
            firstName: 'Max',
            lastName: 'Local',
            geo: ['51.11:10.93:5', '52.52:13.4:20'],
        };

        render(
            <ReceivePaymentRequestCard
                ownUserId="did:key:zMe"
                ownProfile={profileWithGeo}
                voucherStandards={standards}
                onCopyError={vi.fn()}
            />,
        );

        const geoCheckbox = screen.getByTestId('payment-request-include-geo-checkbox') as HTMLInputElement;
        expect(geoCheckbox.disabled).toBe(false);
        expect(geoCheckbox.checked).toBe(true);

        await waitFor(() => {
            const calls = vi.mocked(profileService.encodeTextQrSvg).mock.calls;
            expect(calls[calls.length - 1]?.[0]).toContain('geo=51.11%3A10.93%3A5%2C52.52%3A13.4%3A20');
        });

        fireEvent.click(geoCheckbox);
        expect(geoCheckbox.checked).toBe(false);

        await waitFor(() => {
            const calls = vi.mocked(profileService.encodeTextQrSvg).mock.calls;
            expect(calls[calls.length - 1]?.[0]).not.toContain('geo=');
        });
    });

    it('shows includeOwnWotList checkbox ONLY for trustLevel < 1 contacts and passes flags to PoST send', async () => {
        const profileWithGeo: PublicProfile = {
            id: 'did:key:zMe',
            firstName: 'Max',
            lastName: 'Local',
            geo: ['52.52:13.4:5'],
        };

        render(
            <ReceivePaymentRequestCard
                ownUserId="did:key:zMe"
                ownProfile={profileWithGeo}
                voucherStandards={standards}
                onCopyError={vi.fn()}
            />,
        );

        fireEvent.click(await screen.findByTestId('payment-request-direct-send-toggle'));
        const recipientSelect = await screen.findByTestId('payment-request-direct-recipient-select');

        // Level 1 contact -> zero WoT list checkbox clutter
        fireEvent.change(recipientSelect, { target: { value: 'did:key:zTrustedLevel1' } });
        expect(screen.queryByTestId('payment-request-include-wot-checkbox')).not.toBeInTheDocument();
        expect(screen.queryByTestId('payment-request-include-wot-privacy-hint')).not.toBeInTheDocument();

        // Level 0 contact -> honest includeOwnWotList option + clear-text privacy hint appear
        fireEvent.change(recipientSelect, { target: { value: 'did:key:zUnknownLevel0' } });
        const wotCheckbox = screen.getByTestId('payment-request-include-wot-checkbox') as HTMLInputElement;
        const privacyHint = screen.getByTestId('payment-request-include-wot-privacy-hint');
        expect(privacyHint).toHaveTextContent(/never shared|niemals weitergegeben/i);
        expect(wotCheckbox.checked).toBe(false);
        fireEvent.click(wotCheckbox);
        expect(wotCheckbox.checked).toBe(true);

        fireEvent.click(screen.getByTestId('payment-request-direct-send-btn'));

        await waitFor(() => {
            expect(postService.sendPaymentRequestViaPost).toHaveBeenCalledWith(
                expect.objectContaining({
                    recipientDid: 'did:key:zUnknownLevel0',
                    includeGeo: true,
                    includeOwnWotList: true,
                }),
            );
        });
    });

    it('truncates payment note to 100 chars and shows fallback notice when encodeTextQrSvg rejects', async () => {
        vi.mocked(profileService.encodeTextQrSvg).mockRejectedValue(
            new Error('QR payload exceeds 550 bytes'),
        );

        render(
            <ReceivePaymentRequestCard
                ownUserId="did:key:zMe"
                ownProfile={null}
                voucherStandards={standards}
                onCopyError={vi.fn()}
            />,
        );

        const noteInput = screen.getByTestId('payment-request-note-input') as HTMLInputElement;
        expect(noteInput).toHaveAttribute('maxLength', '100');

        fireEvent.change(noteInput, { target: { value: 'A'.repeat(140) } });
        expect(noteInput.value).toHaveLength(100);

        expect(await screen.findByTestId('payment-request-qr-fallback-notice')).toBeInTheDocument();
    });
});
