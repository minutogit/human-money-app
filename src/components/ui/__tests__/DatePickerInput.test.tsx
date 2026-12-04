import { useState } from 'react';
import { describe, it, expect, vi } from 'vitest';
import { render, screen, fireEvent, act } from '@testing-library/react';
import { DatePickerInput } from '../DatePickerInput';
import { ModalShell } from '../ModalShell';
import { handleMobileBack } from '../../../utils/mobileBackHandler';

describe('DatePickerInput', () => {
    it('opens month popover, enforces min/max bounds and month limits, preserves navigated month on input click, selects a valid day, and closes', () => {
        const onChange = vi.fn();

        function Harness() {
            const [val, setVal] = useState('2026-06-15');
            return (
                <DatePickerInput
                    id="event-date"
                    value={val}
                    min="2026-06-10"
                    max="2026-07-05"
                    onChange={(next) => {
                        setVal(next);
                        onChange(next);
                    }}
                    data-testid="test-date-input"
                />
            );
        }

        render(<Harness />);
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId('date-picker-trigger'));
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        // Month navigation boundary: cannot navigate before min month (June)
        expect(screen.getByTestId('date-picker-prev-month')).toBeDisabled();

        // Day before min is disabled and does not fire onChange
        const disabledMinDay = screen.getByTestId('date-picker-day-2026-06-05');
        expect(disabledMinDay).toBeDisabled();
        fireEvent.click(disabledMinDay);
        expect(onChange).not.toHaveBeenCalled();

        // Navigate to max month (July): next-month button is disabled and days > max are disabled
        fireEvent.click(screen.getByTestId('date-picker-next-month'));
        expect(screen.getByTestId('date-picker-next-month')).toBeDisabled();

        // Clicking input while open keeps the user on July instead of resetting to June
        fireEvent.click(screen.getByTestId('test-date-input'));
        expect(screen.getByTestId('date-picker-day-2026-07-06')).toBeInTheDocument();

        const disabledMaxDay = screen.getByTestId('date-picker-day-2026-07-06');
        expect(disabledMaxDay).toBeDisabled();
        fireEvent.click(disabledMaxDay);
        expect(onChange).not.toHaveBeenCalled();
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        // Valid day updates value and closes popover
        fireEvent.click(screen.getByTestId('date-picker-day-2026-07-04'));
        expect(onChange).toHaveBeenCalledWith('2026-07-04');
        expect(screen.getByTestId('test-date-input')).toHaveValue('2026-07-04');
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();
    });

    it('closes on outside click while staying open when navigating months inside the popover', () => {
        render(
            <div>
                <button type="button" data-testid="outside-area">
                    Outside
                </button>
                <DatePickerInput
                    value="2026-06-15"
                    min="2026-06-01"
                    max="2026-08-31"
                    onChange={vi.fn()}
                    data-testid="test-date-input"
                />
            </div>
        );

        fireEvent.click(screen.getByTestId('test-date-input'));
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        // Clicking inside popover (next month) keeps it open
        fireEvent.click(screen.getByTestId('date-picker-next-month'));
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();
        expect(screen.getByTestId('date-picker-day-2026-07-04')).toBeInTheDocument();

        // Clicking outside closes the popover
        fireEvent.mouseDown(screen.getByTestId('outside-area'));
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();
    });

    it('consumes Escape and Android back in LIFO order without closing parent ModalShell', () => {
        const onModalClose = vi.fn();

        render(
            <ModalShell isOpen={true} onClose={onModalClose} title="Event Ad">
                <DatePickerInput
                    value="2026-06-15"
                    min="2026-06-01"
                    max="2026-08-31"
                    onChange={vi.fn()}
                    data-testid="modal-date-input"
                />
            </ModalShell>
        );

        fireEvent.click(screen.getByTestId('date-picker-trigger'));
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        // First Escape closes only the calendar popover
        fireEvent.keyDown(window, { key: 'Escape' });
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();
        expect(onModalClose).not.toHaveBeenCalled();

        // Re-open and verify Android back button closes only the calendar popover first
        fireEvent.click(screen.getByTestId('date-picker-trigger'));
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();
        act(() => {
            expect(handleMobileBack()).toBe(true);
        });
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();
        expect(onModalClose).not.toHaveBeenCalled();

        // Next back closes the parent ModalShell
        act(() => {
            expect(handleMobileBack()).toBe(true);
        });
        expect(onModalClose).toHaveBeenCalledTimes(1);
    });

    it('repositions on window resize and clamps vertical position on short viewports', () => {
        const originalInnerHeight = window.innerHeight;
        Object.defineProperty(window, 'innerHeight', { configurable: true, value: 560 });

        try {
            render(
                <DatePickerInput
                    value="2026-06-15"
                    min="2026-06-01"
                    max="2026-08-31"
                    onChange={vi.fn()}
                    data-testid="resize-date-input"
                />
            );

            const input = screen.getByTestId('resize-date-input');
            const wrapper = input.parentElement!;
            vi.spyOn(wrapper, 'getBoundingClientRect').mockReturnValue({
                left: 16,
                top: 280,
                right: 260,
                bottom: 324,
                width: 244,
                height: 44,
                x: 16,
                y: 280,
                toJSON: () => ({}),
            });

            fireEvent.click(screen.getByTestId('date-picker-trigger'));
            const popover = screen.getByTestId('date-picker-popover');
            expect(popover).toBeInTheDocument();

            // Flips above on short viewport and clamps top >= 8px (never negative)
            const initialTop = Number.parseFloat(popover.style.top);
            expect(initialTop).toBeGreaterThanOrEqual(8);
            expect(initialTop).toBeLessThanOrEqual(560 - 304 - 8);

            // Soft-keyboard / viewport resize keeps popover open and updates clamped position
            fireEvent(window, new Event('resize'));
            expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();
        } finally {
            Object.defineProperty(window, 'innerHeight', {
                configurable: true,
                value: originalInnerHeight,
            });
            vi.restoreAllMocks();
        }
    });

    it('closes on external scroll while staying open when scrolling inside the popover', () => {
        render(
            <div data-testid="scroll-container">
                <DatePickerInput
                    value="2026-06-15"
                    min="2026-06-01"
                    max="2026-08-31"
                    onChange={vi.fn()}
                    data-testid="scroll-date-input"
                />
            </div>
        );

        fireEvent.click(screen.getByTestId('date-picker-trigger'));
        const popover = screen.getByTestId('date-picker-popover');
        expect(popover).toBeInTheDocument();

        fireEvent.scroll(popover);
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        fireEvent.scroll(screen.getByTestId('scroll-container'));
        expect(screen.queryByTestId('date-picker-popover')).not.toBeInTheDocument();
    });
});
