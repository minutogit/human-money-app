import { describe, it, expect, vi } from 'vitest';
import type { TFunction } from 'i18next';
import {
    getMissingProfileHint,
    formatFieldName,
    translateRuleMessage,
    translateGentleHint,
    getRequiredSignatureProgress,
    getRoleMeta,
    translateSignatureRole,
} from '../signatureHints';
import { VoucherStandardDefinition, PublicProfile } from '../../types';

describe('signatureHints', () => {
    describe('formatFieldName', () => {
        it('formats camelCase to Title Case', () => {
            expect(formatFieldName('someFieldName')).toBe('Some Field Name');
            expect(formatFieldName('needs')).toBe('Needs');
        });

        it('formats snake_case and kebab-case to Title Case', () => {
            expect(formatFieldName('some_field_name')).toBe('Some Field Name');
            expect(formatFieldName('some-field-name')).toBe('Some Field Name');
        });
    });

    describe('getMissingProfileHint', () => {
        const mockStandard = (customRules: Record<string, string>): VoucherStandardDefinition => ({
            immutable: {
                identity: {
                    uuid: 'test-uuid',
                    name: 'Test Standard',
                    issuerId: '0:is@did:key:z6Mkexample',
                },
                blueprint: { unit: 'TST', abbreviation: 'TST' } as VoucherStandardDefinition['immutable']['blueprint'],
                features: {} as VoucherStandardDefinition['immutable']['features'],
                issuance: {
                    allowedSignatureRoles: [],
                } as unknown as VoucherStandardDefinition['immutable']['issuance'],
                customRules: Object.fromEntries(
                    Object.entries(customRules).map(([name, expr]) => [
                        name,
                        { expression: expr, message: 'rule failed' },
                    ])
                ),
            },
            mutable: {} as VoucherStandardDefinition['mutable'],
        });

        const mockProfile: PublicProfile = {
            id: 'did:key:123',
            firstName: 'Alice',
            lastName: 'Smith',
            gender: 'Female',
            email: 'alice@example.com',
            phone: '123456789',
        };

        const rawMockT = (key: string, options?: { defaultValue?: string; field?: string }) => {
            if (key === 'voucher.hint.prefix') return options?.defaultValue || 'This standard likely checks for: ';
            if (key === 'voucher.hint.connectorAnd') return options?.defaultValue || ' and ';
            if (key === 'voucher.hint.connectorComma') return options?.defaultValue || ', ';
            if (key === 'profile.field.gender') return 'Geschlecht';
            if (key === 'profile.field.address') return 'Adresse';
            if (key === 'profile.field.url') return 'Website-Link';
            if (key === 'profile.firstName') return 'Vorname';
            if (key === 'voucher.signRequest.openRuleCheck') return `Prüft: ${options?.field ?? ''}`;
            return options?.defaultValue || key;
        };
        const mockT = rawMockT as unknown as TFunction;

        it('returns null if profile is null', () => {
            const standard = mockStandard({ rule1: 's.details.gender == "Female"' });
            expect(getMissingProfileHint(standard, null, mockT)).toBeNull();
        });

        it('returns null if all required fields are present in profile', () => {
            const standard = mockStandard({ rule1: 's.details.gender == "Female"' });
            expect(getMissingProfileHint(standard, mockProfile, mockT)).toBeNull();
        });

        it('detects missing predefined field and localizes the label', () => {
            const standard = mockStandard({ rule1: 's.details.address != null' });
            const hint = getMissingProfileHint(standard, mockProfile, mockT);
            expect(hint).toBe('This standard likely checks for: Adresse');
        });

        it('detects multiple missing fields and formats them correctly', () => {
            const standard = mockStandard({
                rule1: 's.details.gender != null',
                rule2: 's.details.address != null',
                rule3: 's.details.coordinates != null',
            });
            const incompleteProfile: PublicProfile = {
                id: 'did:key:123',
            };
            const hint = getMissingProfileHint(standard, incompleteProfile, mockT);
            expect(hint).toBe('This standard likely checks for: Geschlecht, Adresse and Coordinates');
        });

        it('handles custom arbitrary fields not in the predefined map', () => {
            const standard = mockStandard({ rule1: 's.details.someCustomField == "xyz"' });
            const hint = getMissingProfileHint(standard, mockProfile, mockT);
            expect(hint).toBe('This standard likely checks for: Some Custom Field');
        });

        it('returns null when customRules is empty', () => {
            const standard = mockStandard({});
            expect(getMissingProfileHint(standard, mockProfile, mockT)).toBeNull();
        });

        it('formats exactly two missing fields with the "and" connector without a comma', () => {
            const standard = mockStandard({
                rule1: 's.details.gender != null',
                rule2: 's.details.address != null',
            });
            const incompleteProfile: PublicProfile = {
                id: 'did:key:123',
            };
            expect(getMissingProfileHint(standard, incompleteProfile, mockT)).toBe(
                'This standard likely checks for: Geschlecht and Adresse'
            );
        });

        it('treats whitespace-only strings and empty address objects as missing while accepting any non-empty address subfield', () => {
            const standard = mockStandard({
                rule1: 's.details.gender != null',
                rule2: 's.details.address != null',
            });
            const whitespaceProfile: PublicProfile = {
                id: 'did:key:123',
                gender: '   ',
                address: { street: '  ', city: '', zipCode: '' },
            };
            expect(getMissingProfileHint(standard, whitespaceProfile, mockT)).toBe(
                'This standard likely checks for: Geschlecht and Adresse'
            );

            const validCityProfile: PublicProfile = {
                id: 'did:key:123',
                gender: 'Female',
                address: { city: 'Berlin' },
            };
            expect(getMissingProfileHint(standard, validCityProfile, mockT)).toBeNull();
        });

        it('deduplicates repeated field references across multiple CEL rules', () => {
            const standard = mockStandard({
                rule1: 's.details.address != null',
                rule2: 'has(s.details.address)',
            });
            expect(getMissingProfileHint(standard, mockProfile, mockT)).toBe(
                'This standard likely checks for: Adresse'
            );
        });
    });

    describe('translateRuleMessage', () => {
        it('translates ISO 5218 male and female guarantor balance rules', () => {
            const tSpy = vi.fn((key: string, options?: { defaultValue?: string }) => `${key}:${options?.defaultValue ?? ''}`);
            const t = tSpy as unknown as TFunction;

            expect(
                translateRuleMessage(
                    'According to ISO 5218, exactly one male (1) guarantor is required.',
                    t
                )
            ).toBe(
                'voucher.rule.genderBalanceMale:According to ISO 5218, exactly one male (1) guarantor is required.'
            );
            expect(
                translateRuleMessage(
                    'According to ISO 5218, exactly one female (2) guarantor is required.',
                    t
                )
            ).toBe(
                'voucher.rule.genderBalanceFemale:According to ISO 5218, exactly one female (2) guarantor is required.'
            );
        });

        it('returns unrecognized rule messages verbatim', () => {
            const tSpy = vi.fn();
            const t = tSpy as unknown as TFunction;

            expect(translateRuleMessage('Minimum 2 guarantors required', t)).toBe(
                'Minimum 2 guarantors required'
            );
            expect(tSpy).not.toHaveBeenCalled();
        });
    });

    describe('translateGentleHint', () => {
        const rawT = (key: string, options?: { defaultValue?: string; field?: string }) => {
            if (key === 'profile.field.geo') return 'Region';
            if (key === 'profile.field.coordinates') return 'Koordinaten';
            if (key === 'profile.field.url') return 'Webseite';
            if (key === 'profile.firstName') return 'Vorname';
            if (key === 'voucher.signRequest.openRuleCheck') return `Prüft: ${options?.field ?? ''}`;
            return options?.defaultValue ?? key;
        };
        const t = rawT as unknown as TFunction;

        it('translates known core gentle hints and maps aliases like location, website, and snake_case fields', () => {
            expect(translateGentleHint('Note: An open rule checks for your location', t)).toBe(
                'Prüft: Region'
            );
            expect(translateGentleHint('Note: An open rule checks for your website', t)).toBe(
                'Prüft: Webseite'
            );
            expect(translateGentleHint('Note: An open rule checks for your first_name', t)).toBe(
                'Prüft: Vorname'
            );
            expect(translateGentleHint('Note: An open rule checks for your custom_badge', t)).toBe(
                'Prüft: Custom Badge'
            );
        });

        it('returns non-matching gentle hint strings unchanged', () => {
            const tSpy = vi.fn();
            expect(translateGentleHint('Some other info message', tSpy as unknown as TFunction)).toBe(
                'Some other info message'
            );
            expect(tSpy).not.toHaveBeenCalled();
        });
    });

    describe('getRequiredSignatureProgress', () => {
        const mockT = ((key: string, opts?: Record<string, unknown>) => {
            if (key === 'voucher.role.guarantor') return 'Bürge';
            if (key === 'voucher.role.notary') return 'Notar';
            if (key === 'voucher.guarantorStatusCount') {
                return `${opts?.current} von ${opts?.required} Bürgen vorhanden`;
            }
            if (key === 'voucher.guarantorStatusBothMissing') return 'both-missing';
            return (opts?.defaultValue as string) ?? key;
        }) as unknown as TFunction;

        const baseStandard = (min = 0, max = 5, customRules = {}): VoucherStandardDefinition => ({
            immutable: {
                identity: { uuid: 'u', name: 'Test', issuerId: '0:i@did:key:z' },
                blueprint: { unit: 'T' },
                features: {
                    allowPartialTransfers: true,
                    balancesAreSummable: true,
                    testOnly: false,
                    amountDecimalPlaces: 2,
                    privacyMode: 'flexible',
                    allowedTTypes: ['init'],
                },
                issuance: {
                    validityDurationRange: ['P1Y', 'P5Y'],
                    issuanceMinimumValidityDuration: 'P1Y',
                    additionalSignaturesRange: [min, max],
                    allowedSignatureRoles: ['guarantor', 'notary'],
                },
                customRules,
            },
            mutable: {
                revision: 1,
                metadata: { issuerName: 'Test', keywords: [] },
                appConfig: {},
                i18n: {},
            },
        });

        it('computes single-role and multi-role per-voucher requiredSignatures progress', () => {
            const single = getRequiredSignatureProgress(
                {
                    signatures: [
                        { voucherId: 'v', signatureId: 'c', signerId: 'did:c', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'creator' },
                        { voucherId: 'v', signatureId: 'g1', signerId: 'did:g1', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'guarantor' },
                        { voucherId: 'v', signatureId: 'w1', signerId: 'did:w1', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'witness' },
                    ],
                    requiredSignatures: { guarantor: 5 },
                },
                baseStandard(1, 10),
                mockT,
            );
            expect(single.allSatisfied).toBe(false);
            expect(single.summary).toBe('1 von 5 Bürgen vorhanden');
            expect(single.items).toEqual([
                { role: 'guarantor', label: 'Bürge', current: 1, required: 5, satisfied: false },
            ]);

            const multi = getRequiredSignatureProgress(
                {
                    signatures: [
                        { voucherId: 'v', signatureId: 'g1', signerId: 'did:g1', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'guarantor' },
                        { voucherId: 'v', signatureId: 'g2', signerId: 'did:g2', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'guarantor' },
                        { voucherId: 'v', signatureId: 'n1', signerId: 'did:n1', signature: 's', signatureTime: '2026-01-01T00:00:00Z', role: 'notary' },
                    ],
                    requiredSignatures: { guarantor: 3, notary: 1 },
                },
                baseStandard(0, 10),
                mockT,
            );
            expect(multi.allSatisfied).toBe(false);
            expect(multi.summary).toBe('Bürge: 2 / 3, Notar: 1 / 1');
            expect(multi.items[1].satisfied).toBe(true);
        });

        it('falls back to Minuto gender-parity and standard minimum when requiredSignatures is empty', () => {
            const minuto = baseStandard(2, 2, {
                m: { expression: "s.details.gender == '1'", message: '' },
                f: { expression: "s.details.gender == '2'", message: '' },
            });
            const res = getRequiredSignatureProgress({ signatures: [] }, minuto, mockT);
            expect(res.summary).toBe('both-missing');
            expect(res.allSatisfied).toBe(false);
        });

        it('tracks _total progress item when standard minRequired exceeds sum of requiredSignatures', () => {
            const std = baseStandard(3, 5);
            const sig = (id: string, role: string) => ({
                voucherId: 'v',
                signatureId: id,
                signerId: `did:${id}`,
                signature: 's',
                signatureTime: '2026-01-01T00:00:00Z',
                role,
            });
            const partial = getRequiredSignatureProgress(
                {
                    requiredSignatures: { guarantor: 1 },
                    signatures: [sig('g1', 'guarantor')],
                },
                std,
                mockT,
            );
            expect(partial.allSatisfied).toBe(false);
            expect(partial.items).toEqual([
                {
                    role: 'guarantor',
                    label: 'Bürge',
                    current: 1,
                    required: 1,
                    satisfied: true,
                },
                {
                    role: '_total',
                    label: 'Additional signatures (total)',
                    current: 1,
                    required: 3,
                    satisfied: false,
                },
            ]);

            const complete = getRequiredSignatureProgress(
                {
                    requiredSignatures: { guarantor: 1 },
                    signatures: [sig('g1', 'guarantor'), sig('n1', 'notary'), sig('n2', 'notary')],
                },
                std,
                mockT,
            );
            expect(complete.allSatisfied).toBe(true);
            expect(complete.items.find((i) => i.role === '_total')).toEqual({
                role: '_total',
                label: 'Additional signatures (total)',
                current: 3,
                required: 3,
                satisfied: true,
            });
        });

        it('uses single non-guarantor role label in summary when standard defines minRequired with one allowed role', () => {
            const approverStd = {
                ...baseStandard(2, 2),
                immutable: {
                    ...baseStandard(2, 2).immutable,
                    issuance: {
                        ...baseStandard(2, 2).immutable.issuance,
                        allowedSignatureRoles: ['approver'],
                    },
                },
            };
            const tMap = ((key: string, opts?: Record<string, unknown>) => {
                if (key === 'voucher.role.approver') return 'Freigeber';
                return (opts?.defaultValue as string) ?? key;
            }) as unknown as TFunction;

            const res = getRequiredSignatureProgress({ signatures: [] }, approverStd, tMap);
            expect(res.items[0].role).toBe('approver');
            expect(res.summary).toBe('0 / 2 Freigeber');
            expect(res.allSatisfied).toBe(false);
        });
    });

    describe('getRoleMeta', () => {
        it('returns liability=true only for guarantor and distinct metadata for all 6 canonical roles and custom fallback', () => {
            expect(getRoleMeta('guarantor')).toEqual({
                role: 'guarantor',
                category: 'liability',
                carriesLiability: true,
                isKnown: true,
                descriptionKey: 'voucher.roleDesc.guarantor',
            });
            for (const nonLiable of ['approver', 'witness', 'auditor', 'trustee', 'notary'] as const) {
                const meta = getRoleMeta(nonLiable);
                expect(meta.isKnown).toBe(true);
                expect(meta.carriesLiability).toBe(false);
                expect(meta.descriptionKey).toBe(`voucher.roleDesc.${nonLiable}`);
            }
            expect(getRoleMeta('municipal_clerk')).toEqual({
                role: 'municipal_clerk',
                category: 'custom',
                carriesLiability: false,
                isKnown: false,
                descriptionKey: 'voucher.roleCustomHint',
            });
        });

        it('normalizes mixed-case and surrounding whitespace in translateSignatureRole', () => {
            const tMock = ((key: string, opts?: Record<string, unknown>) => {
                if (key === 'voucher.role.guarantor') return 'Bürge';
                return (opts?.defaultValue as string) ?? key;
            }) as unknown as TFunction;

            expect(translateSignatureRole('  Guarantor ', tMock)).toBe('Bürge');
            expect(translateSignatureRole('  Custom_Role ', tMock)).toBe('Custom Role');
        });
    });
});
