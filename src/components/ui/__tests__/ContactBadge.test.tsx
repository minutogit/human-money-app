import { render, screen } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { ContactBadge } from '../ContactBadge';
import { UiModeProvider } from '../../../context/UiModeContext';
import { findContactByDid } from '../../../utils/userIdHelper';
import type { Contact } from '../../../types';

describe('ContactBadge & canonical DID contact resolution', () => {
    const canonicalDid = 'did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH';
    const unknownDid = 'did:key:z6MkrUnknownPerson999999999999999999999999999';

    const contacts: Contact[] = [
        {
            did: canonicalDid,
            profile: { id: canonicalDid, firstName: 'Lena', lastName: 'Krenn' },
            tags: [],
            addedAt: '2026-01-01T00:00:00Z',
            syncs: [],
        },
    ];

    it('matches exact canonical contacts via findContactByDid and rejects legacy prefixed DIDs', () => {
        const matched = findContactByDid(contacts, canonicalDid);
        expect(matched?.did).toBe(canonicalDid);
        expect(matched?.profile.firstName).toBe('Lena');
        expect(findContactByDid(contacts, `garden:ab12@${canonicalDid}`)).toBeUndefined();
    });

    it('never exposes did:key in Simple mode for unknown DIDs and reveals it only in Expert mode', () => {
        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <ContactBadge did={unknownDid} contacts={contacts} />
            </UiModeProvider>
        );

        expect(screen.getByText('Unknown person')).toBeInTheDocument();
        expect(screen.queryByText(/did:key:/)).not.toBeInTheDocument();
        unmount();

        render(
            <UiModeProvider initialMode="expert">
                <ContactBadge did={unknownDid} contacts={contacts} />
            </UiModeProvider>
        );

        expect(screen.getByText('Unknown person')).toBeInTheDocument();
        expect(screen.getByText(/did:key:z6MkrUnknown/)).toBeInTheDocument();
    });

    it('never leaks raw did:key fallbackName on an unnamed saved contact in Simple mode', () => {
        const unnamedContacts: Contact[] = [
            {
                did: unknownDid,
                profile: { id: unknownDid },
                tags: [],
                addedAt: '2026-01-01T00:00:00Z',
                syncs: [],
            },
        ];

        render(
            <UiModeProvider initialMode="simple">
                <ContactBadge did={unknownDid} contacts={unnamedContacts} fallbackName={unknownDid} />
            </UiModeProvider>
        );

        expect(screen.getByText('Unnamed user')).toBeInTheDocument();
        expect(screen.queryByText(/did:key:/)).not.toBeInTheDocument();
    });
});
