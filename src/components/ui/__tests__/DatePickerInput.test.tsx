import { useState } from 'react';
import { describe, it, expect, vi } from 'vitest';
import { render, screen, fireEvent } from '@testing-library/react';
import { DatePickerInput } from '../DatePickerInput';
import { ModalShell } from '../ModalShell';

describe('DatePickerInput', () => {
    it('opens month popover, enforces min/max bounds, selects a valid day, and closes', () => {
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

        // Day before min is disabled and does not fire onChange
        const disabledDay = screen.getByTestId('date-picker-day-2026-06-05');
        expect(disabledDay).toBeDisabled();
        fireEvent.click(disabledDay);
        expect(onChange).not.toHaveBeenCalled();
        expect(screen.getByTestId('date-picker-popover')).toBeInTheDocument();

        // Valid day updates value and closes popover
        fireEvent.click(screen.getByTestId('date-picker-day-2026-06-20'));
        expect(onChange).toHaveBeenCalledWith('2026-06-20');
        expect(screen.getByTestId('test-date-input')).toHaveValue('2026-06-20');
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

    it('consumes Escape to close only the calendar popover without closing parent ModalShell', () => {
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

        // Second Escape (with popover closed) closes the parent ModalShell
        fireEvent.keyDown(window, { key: 'Escape' });
        expect(onModalClose).toHaveBeenCalledTimes(1);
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
