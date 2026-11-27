import { render, screen, fireEvent } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { VoucherBasicsForm } from '../VoucherBasicsForm';
import { VoucherStandardDefinition, UiMode } from '../../../types';
import { UiModeProvider } from '../../../context/UiModeContext';

const mockStandardsWithNames = [
    { id: 'freetaler_v1', displayName: 'FreeTaler', content: '...' },
    { id: 'minuto_v1', displayName: 'Minuto', content: '...' },
];

const mockParsedStandard: VoucherStandardDefinition = {
    immutable: {
        identity: { uuid: 'freetaler-uuid', name: 'FreeTaler', issuerId: '0:is@did:key:z6Mkexample' },
        blueprint: { unit: 'Taler', abbreviation: 'Taler', collateralType: 'personal_guarantee' },
        features: {
            allowPartialTransfers: true,
            balancesAreSummable: true,
            testOnly: false,
            amountDecimalPlaces: 4,
            privacyMode: 'public',
            allowedTTypes: [],
        },
        issuance: {
            validityDurationRange: [],
            issuanceMinimumValidityDuration: 'P1Y',
            additionalSignaturesRange: [],
            allowedSignatureRoles: [],
        },
        customRules: {},
    },
    mutable: {
        revision: 1,
        metadata: { issuerName: 'Human Money Project', keywords: [] },
        appConfig: { defaultValidityDuration: 'P1Y' },
        i18n: {},
    },
};

function renderForm(
    overrides?: Partial<React.ComponentProps<typeof VoucherBasicsForm>>,
    uiMode: UiMode = 'simple',
) {
    return render(
        <UiModeProvider initialMode={uiMode}>
            <VoucherBasicsForm
                standards={mockStandardsWithNames}
                selectedStandardId=""
                onStandardChange={() => {}}
                amount=""
                onAmountChange={() => {}}
                validityValue={1}
                onValidityValueChange={() => {}}
                validityUnit="Y"
                onValidityUnitChange={() => {}}
                nonRedeemable={false}
                onNonRedeemableChange={() => {}}
                isLoading={false}
                errors={{}}
                standardRef={{ current: null }}
                amountRef={{ current: null }}
                {...overrides}
            />
        </UiModeProvider>
    );
}

describe('VoucherBasicsForm', () => {
    beforeEach(() => {
        localStorage.clear();
    });

    it('renders human-readable standard names in the dropdown', () => {
        renderForm();

        const option = screen.getByText('FreeTaler');
        expect(option).toBeInTheDocument();
        expect(option.tagName).toBe('OPTION');

        // Also verify the raw ID is NOT shown as text
        const rawOption = screen.queryByText('freetaler_v1');
        expect(rawOption).toBeNull();
    });

    it('hides manage-standards and validity disclosure in simple mode and shows them in expert mode', async () => {
        const onManageStandards = vi.fn();

        const { unmount } = renderForm({ onManageStandards });
        expect(screen.queryByTestId('manage-standards-button')).not.toBeInTheDocument();
        expect(screen.queryByTestId('voucher-validity-toggle')).not.toBeInTheDocument();
        unmount();

        renderForm({ onManageStandards }, 'expert');

        const manageBtn = screen.getByTestId('manage-standards-button');
        expect(manageBtn).toBeInTheDocument();
        expect(screen.getByTestId('voucher-validity-toggle')).toBeInTheDocument();

        await userEvent.click(manageBtn);
        expect(onManageStandards).toHaveBeenCalledTimes(1);
    });

    it('renders short standard description when parsedStandard is provided', () => {
        renderForm({
            selectedStandardId: 'freetaler_v1',
            parsedStandard: mockParsedStandard,
        });

        const summary = screen.getByTestId('standard-short-description');
        expect(summary).toHaveTextContent('FreeTaler — Voucher denominated in Taler.');
    });

    it('propagates standard, amount, and test/real mode callbacks and styles errors', () => {
        const onStandardChange = vi.fn();
        const onAmountChange = vi.fn();
        const onNonRedeemableChange = vi.fn();

        const { container } = renderForm({
            onStandardChange,
            onAmountChange,
            onNonRedeemableChange,
            nonRedeemable: true,
            errors: { standard: true, amount: true },
        });

        const typeSelect = container.querySelector('#voucher-type') as HTMLSelectElement;
        expect(typeSelect.className).toContain('border-rose-500');
        fireEvent.change(typeSelect, { target: { value: 'minuto_v1' } });
        expect(onStandardChange).toHaveBeenCalledWith('minuto_v1');

        const amountInput = container.querySelector('#voucher-amount') as HTMLInputElement;
        expect(amountInput.className).toContain('border-rose-500');
        fireEvent.change(amountInput, { target: { value: '12.50' } });
        expect(onAmountChange).toHaveBeenCalledWith('12.50');

        fireEvent.click(screen.getByTestId('voucher-mode-real'));
        expect(onNonRedeemableChange).toHaveBeenCalledWith(false);
    });

    it('expands validity disclosure in expert mode and propagates validity value and unit changes', () => {
        const onValidityValueChange = vi.fn();
        const onValidityUnitChange = vi.fn();

        renderForm(
            {
                onValidityValueChange,
                onValidityUnitChange,
            },
            'expert',
        );

        fireEvent.click(screen.getByTestId('voucher-validity-toggle'));
        const content = screen.getByTestId('voucher-validity-content');

        const valInput = content.querySelector('input[type="number"]') as HTMLInputElement;
        fireEvent.change(valInput, { target: { value: '3' } });
        expect(onValidityValueChange).toHaveBeenCalledWith(3);

        const unitSelect = content.querySelector('select') as HTMLSelectElement;
        fireEvent.change(unitSelect, { target: { value: 'M' } });
        expect(onValidityUnitChange).toHaveBeenCalledWith('M');
    });

    it('locks real voucher mode and shows explanatory hint when isTestOnlyLocked is true', () => {
        const onNonRedeemableChange = vi.fn();
        renderForm({
            nonRedeemable: true,
            isTestOnlyLocked: true,
            onNonRedeemableChange,
        });

        const realBtn = screen.getByTestId('voucher-mode-real') as HTMLButtonElement;
        expect(realBtn).toBeDisabled();
        expect(screen.getByTestId('voucher-test-only-lock-hint')).toBeInTheDocument();

        fireEvent.click(realBtn);
        expect(onNonRedeemableChange).not.toHaveBeenCalled();
    });

    it('renders all 4 signature-requirement UI states cleanly based on standard issuance rules', () => {
        // 1. max == 0 -> hidden
        const { rerender } = renderForm({ parsedStandard: mockParsedStandard });
        expect(screen.queryByTestId('required-signatures-readonly')).not.toBeInTheDocument();
        expect(screen.queryByTestId('required-signatures-card')).not.toBeInTheDocument();
        expect(screen.queryByTestId('required-signatures-advanced-toggle')).not.toBeInTheDocument();

        // 2. min == max && 1 role (Minuto [2, 2]) -> read-only info box
        const minutoLike: VoucherStandardDefinition = {
            ...mockParsedStandard,
            immutable: {
                ...mockParsedStandard.immutable,
                issuance: {
                    ...mockParsedStandard.immutable.issuance,
                    additionalSignaturesRange: [2, 2],
                    allowedSignatureRoles: ['guarantor'],
                },
            },
        };
        rerender(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="minuto_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={minutoLike}
                />
            </UiModeProvider>
        );
        expect(screen.getByTestId('required-signatures-readonly')).toBeInTheDocument();
        expect(screen.queryByTestId('required-sig-inc-guarantor')).not.toBeInTheDocument();

        // 3. min > 0 && min < max ([1, 10]) -> visible stepper card in simple mode
        const onReqChange = vi.fn();
        const variableStd: VoucherStandardDefinition = {
            ...mockParsedStandard,
            immutable: {
                ...mockParsedStandard.immutable,
                issuance: {
                    ...mockParsedStandard.immutable.issuance,
                    additionalSignaturesRange: [1, 10],
                    allowedSignatureRoles: ['guarantor'],
                },
            },
        };
        rerender(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="var"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={variableStd}
                    requiredSignatures={{ guarantor: 2 }}
                    onRequiredSignaturesChange={onReqChange}
                />
            </UiModeProvider>
        );
        expect(screen.getByTestId('required-signatures-card')).toBeInTheDocument();
        expect(screen.getByTestId('required-sig-count-guarantor')).toHaveTextContent('2');
        fireEvent.click(screen.getByTestId('required-sig-inc-guarantor'));
        expect(onReqChange).toHaveBeenCalledWith({ guarantor: 3 });

        // 4. min == 0 && max > 0 (FreeTaler [0, 3]) -> hidden in simple mode, tucked under Advanced in expert mode
        const optionalStd: VoucherStandardDefinition = {
            ...mockParsedStandard,
            immutable: {
                ...mockParsedStandard.immutable,
                issuance: {
                    ...mockParsedStandard.immutable.issuance,
                    additionalSignaturesRange: [0, 3],
                    allowedSignatureRoles: ['guarantor'],
                },
            },
        };
        rerender(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="freetaler_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={optionalStd}
                />
            </UiModeProvider>
        );
        expect(screen.queryByTestId('required-signatures-advanced-toggle')).not.toBeInTheDocument();

        rerender(
            <UiModeProvider initialMode="expert">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="freetaler_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={optionalStd}
                />
            </UiModeProvider>
        );
        expect(screen.getByTestId('required-signatures-advanced-toggle')).toBeInTheDocument();
    });

    it('enforces decrement/lower/upper bounds and multi-role sum capping on steppers', () => {
        const onReqChange = vi.fn();
        const singleRangeStd: VoucherStandardDefinition = {
            ...mockParsedStandard,
            immutable: {
                ...mockParsedStandard.immutable,
                issuance: {
                    ...mockParsedStandard.immutable.issuance,
                    additionalSignaturesRange: [2, 5],
                    allowedSignatureRoles: ['guarantor'],
                },
            },
        };

        const { rerender } = render(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="freetaler_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={singleRangeStd}
                    requiredSignatures={{ guarantor: 2 }}
                    onRequiredSignaturesChange={onReqChange}
                />
            </UiModeProvider>,
        );

        // At lower bound (2 == min): decrement disabled, increment enabled
        expect(screen.getByTestId('required-sig-dec-guarantor')).toBeDisabled();
        expect(screen.getByTestId('required-sig-inc-guarantor')).toBeEnabled();

        // At upper bound (5 == max): increment disabled, decrement enabled & emits 4
        rerender(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="freetaler_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={singleRangeStd}
                    requiredSignatures={{ guarantor: 5 }}
                    onRequiredSignaturesChange={onReqChange}
                />
            </UiModeProvider>,
        );
        expect(screen.getByTestId('required-sig-inc-guarantor')).toBeDisabled();
        expect(screen.getByTestId('required-sig-dec-guarantor')).toBeEnabled();
        fireEvent.click(screen.getByTestId('required-sig-dec-guarantor'));
        expect(onReqChange).toHaveBeenCalledWith({ guarantor: 4 });

        // Multi-role sum cap: guarantor=3 + witness=2 == max 5 locks both increment buttons,
        // while decrementing guarantor keeps witness=2 untouched
        const multiRoleStd: VoucherStandardDefinition = {
            ...mockParsedStandard,
            immutable: {
                ...mockParsedStandard.immutable,
                issuance: {
                    ...mockParsedStandard.immutable.issuance,
                    additionalSignaturesRange: [2, 5],
                    allowedSignatureRoles: ['guarantor', 'witness'],
                },
            },
        };
        onReqChange.mockClear();
        rerender(
            <UiModeProvider initialMode="simple">
                <VoucherBasicsForm
                    standards={mockStandardsWithNames}
                    selectedStandardId="freetaler_v1"
                    onStandardChange={() => {}}
                    amount=""
                    onAmountChange={() => {}}
                    validityValue={1}
                    onValidityValueChange={() => {}}
                    validityUnit="Y"
                    onValidityUnitChange={() => {}}
                    nonRedeemable={true}
                    onNonRedeemableChange={() => {}}
                    isLoading={false}
                    errors={{}}
                    standardRef={{ current: null }}
                    amountRef={{ current: null }}
                    parsedStandard={multiRoleStd}
                    requiredSignatures={{ guarantor: 3, witness: 2 }}
                    onRequiredSignaturesChange={onReqChange}
                />
            </UiModeProvider>,
        );
        expect(screen.getByTestId('required-sig-inc-guarantor')).toBeDisabled();
        expect(screen.getByTestId('required-sig-inc-witness')).toBeDisabled();
        fireEvent.click(screen.getByTestId('required-sig-dec-guarantor'));
        expect(onReqChange).toHaveBeenCalledWith({ guarantor: 2, witness: 2 });
    });
});
