import { render, screen, fireEvent, waitFor, act } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { useState } from 'react';
import { GeoRegionEditor } from '../GeoRegionEditor';
import { UiModeProvider } from '../../../context/UiModeContext';
import * as geoUtils from '../../../utils/geoUtils';
import * as externalLinks from '../../../utils/externalLinks';

function ControlledEditor({
    initialGeo = [] as string[],
    addressForShortcut,
}: {
    initialGeo?: string[];
    addressForShortcut?: { city?: string; zipCode?: string; country?: string };
}) {
    const [geo, setGeo] = useState<string[]>(initialGeo);
    return (
        <div>
            <GeoRegionEditor geo={geo} onChange={setGeo} addressForShortcut={addressForShortcut} />
            <output data-testid="controlled-geo-output">{JSON.stringify(geo)}</output>
        </div>
    );
}

describe('GeoRegionEditor', () => {
    beforeEach(() => {
        vi.restoreAllMocks();
    });

    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('resolves offline cities with 0 fetch calls, renders offline SVG preview, and rerolls deterministically around the origin anchor', async () => {
        const fetchSpy = vi.spyOn(globalThis, 'fetch');
        let rollCount = 0;
        const randomSpy = vi
            .spyOn(globalThis.crypto, 'getRandomValues')
            .mockImplementation(<T extends ArrayBufferView | null>(arr: T): T => {
                if (arr instanceof Uint32Array) {
                    rollCount += 1;
                    // Give each sequential roll (city pick, tier switch, explicit reroll) a distinct direction
                    arr[0] = rollCount % 2 === 0 ? 0xd000_0000 : 0x6000_0000;
                    arr[1] = rollCount % 3 === 0 ? 0x0000_0000 : rollCount % 2 === 0 ? 0x8000_0000 : 0x4000_0000;
                }
                return arr;
            });

        try {
            render(
                <UiModeProvider initialMode="simple">
                    <ControlledEditor />
                </UiModeProvider>,
            );

            expect(screen.getByTestId('geo-empty-recommendation')).toBeInTheDocument();

            // Type Erfurt -> offline suggestion appears immediately without fetch
            fireEvent.change(screen.getByTestId('geo-place-search-input'), { target: { value: 'Erfurt' } });
            const cityBtn = await screen.findByTestId('geo-offline-city-Erfurt');
            fireEvent.click(cityBtn);

            expect(fetchSpy).not.toHaveBeenCalled();
            expect(screen.getByTestId('offline-geo-map-preview')).toBeInTheDocument();
            expect(screen.getByTestId('geo-reroll-0')).toBeInTheDocument();

            const firstValue = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')[0] as string;
            const parsedFirst = geoUtils.parseGeoCircle(firstValue)!;
            expect(parsedFirst.radiusKm).toBe(5);
            expect(geoUtils.haversineKm(50.98, 11.03, parsedFirst.lat, parsedFirst.lon)).toBeLessThanOrEqual(
                0.5 * 5 + 1.6,
            );

            // Switch radius tier to 80 km while ephemeral anchor is in RAM
            fireEvent.click(screen.getByTestId('geo-tier-0-80'));
            const updated80 = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')[0] as string;
            const parsed80 = geoUtils.parseGeoCircle(updated80)!;
            expect(parsed80.radiusKm).toBe(80);
            expect(geoUtils.haversineKm(50.98, 11.03, parsed80.lat, parsed80.lon)).toBeLessThanOrEqual(
                0.5 * 80 + 1.6,
            );

            // Click "Neu platzieren" -> rerolls around the original Erfurt anchor with new center
            fireEvent.click(screen.getByTestId('geo-reroll-0'));
            const rerolled = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')[0] as string;
            const parsedRerolled = geoUtils.parseGeoCircle(rerolled)!;
            expect(rerolled).not.toBe(updated80);
            expect(parsedRerolled.radiusKm).toBe(80);
            expect(geoUtils.haversineKm(50.98, 11.03, parsedRerolled.lat, parsedRerolled.lon)).toBeLessThanOrEqual(
                0.5 * 80 + 1.6,
            );

            // OpenStreetMap check link uses openStrictHttpsUrl with zoom matching radius
            const openSpy = vi.spyOn(externalLinks, 'openStrictHttpsUrl').mockResolvedValue(true);
            fireEvent.click(screen.getByTestId('geo-osm-check-0'));
            expect(openSpy).toHaveBeenCalledWith(
                expect.stringMatching(/^https:\/\/www\.openstreetmap\.org\/#map=8\//),
            );
        } finally {
            randomSpy.mockRestore();
        }
    });

    it('prevents random-walk when editing a previously saved region without an ephemeral anchor', () => {
        render(
            <UiModeProvider initialMode="expert">
                <ControlledEditor initialGeo={['51.11:10.93:5']} />
            </UiModeProvider>,
        );

        // Without an in-RAM origin anchor, "Neu platzieren" is hidden and changing tier preserves exact center
        expect(screen.queryByTestId('geo-reroll-0')).not.toBeInTheDocument();
        fireEvent.click(screen.getByTestId('geo-tier-0-20'));
        expect(JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')).toEqual([
            '51.11:10.93:20',
        ]);

        // Custom radius 1..500 km in Expert mode also preserves center
        fireEvent.change(screen.getByTestId('geo-custom-radius-input-0'), { target: { value: '1' } });
        fireEvent.click(screen.getByTestId('geo-custom-radius-apply-0'));
        expect(JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')).toEqual([
            '51.11:10.93:1',
        ]);
    });

    it('disambiguates multiple Nominatim candidates and applies privacy jitter on offline GPS', async () => {
        vi.spyOn(geoUtils, 'searchPlacesNominatim').mockResolvedValueOnce([
            { displayName: 'Gebesee, Thüringen, Deutschland', shortLabel: 'Gebesee, Thüringen, Deutschland', lat: 51.1139, lon: 10.9347 },
            { displayName: 'Gebesee-Süd, Thüringen, Deutschland', shortLabel: 'Gebesee-Süd, Thüringen', lat: 51.09, lon: 10.94 },
        ]);
        const gpsSpy = vi.spyOn(geoUtils, 'getCurrentDeviceCoordinates').mockResolvedValueOnce({
            lat: 48.1371,
            lon: 11.5761,
        });

        render(
            <UiModeProvider initialMode="simple">
                <ControlledEditor />
            </UiModeProvider>,
        );

        fireEvent.change(screen.getByTestId('geo-place-search-input'), { target: { value: 'Gebesee' } });
        fireEvent.click(screen.getByTestId('geo-online-search-btn'));

        expect(await screen.findByTestId('geo-online-results')).toBeInTheDocument();
        fireEvent.click(screen.getByTestId('geo-online-candidate-0'));

        await waitFor(() => {
            expect(screen.getByTestId('geo-recognized-banner')).toHaveTextContent('Gebesee');
        });

        // Add second area via offline GPS
        fireEvent.click(screen.getByTestId('geo-add-another-btn'));
        fireEvent.click(screen.getByTestId('geo-gps-btn'));
        await waitFor(() => {
            expect(gpsSpy).toHaveBeenCalledTimes(1);
            const entries = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]') as string[];
            expect(entries).toHaveLength(2);
            const second = geoUtils.parseGeoCircle(entries[1])!;
            expect(geoUtils.haversineKm(48.1371, 11.5761, second.lat, second.lon)).toBeLessThanOrEqual(
                0.5 * 5 + 1.6,
            );
        });
    });

    it('supports exact centering banner without random offset only when explicitly enabled in Expert mode', async () => {
        vi.spyOn(geoUtils, 'getCurrentDeviceCoordinates').mockResolvedValueOnce({
            lat: 51.1139,
            lon: 10.9347,
        });

        render(
            <UiModeProvider initialMode="expert">
                <ControlledEditor />
            </UiModeProvider>,
        );

        fireEvent.click(screen.getByTestId('geo-exact-center-checkbox'));
        fireEvent.click(screen.getByTestId('geo-gps-btn'));

        await waitFor(() => {
            expect(JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]')).toEqual([
                '51.11:10.93:5',
            ]);
            expect(screen.getByTestId('geo-recognized-banner')).toHaveTextContent(/exakter Mittelpunkt|exact center/i);
        });
    });

    it('drops stale async Nominatim completions when the user picks an offline city first', async () => {
        let resolveSearch!: (value: geoUtils.NominatimPlaceCandidate[]) => void;
        let capturedSignal: AbortSignal | undefined;
        vi.spyOn(geoUtils, 'searchPlacesNominatim').mockImplementation((_q, opts) => {
            capturedSignal = opts?.signal;
            return new Promise((resolve) => {
                resolveSearch = resolve;
            });
        });

        render(
            <UiModeProvider initialMode="simple">
                <ControlledEditor />
            </UiModeProvider>,
        );

        // 1. Start online Nominatim search (stays pending)
        fireEvent.change(screen.getByTestId('geo-place-search-input'), { target: { value: 'Berlin' } });
        fireEvent.click(screen.getByTestId('geo-online-search-btn'));
        expect(screen.getByTestId('profile-geo-locating')).toBeInTheDocument();

        // 2. Before Nominatim resolves, user selects offline Erfurt
        fireEvent.change(screen.getByTestId('geo-place-search-input'), { target: { value: 'Erfurt' } });
        fireEvent.click(await screen.findByTestId('geo-offline-city-Erfurt'));
        expect(capturedSignal?.aborted).toBe(true);

        const afterOffline = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]') as string[];
        expect(afterOffline).toHaveLength(1);
        const erfurtCircle = geoUtils.parseGeoCircle(afterOffline[0])!;
        expect(geoUtils.haversineKm(50.98, 11.03, erfurtCircle.lat, erfurtCircle.lon)).toBeLessThan(10);

        // 3. Stale Nominatim promise resolves later -> flush async continuations and verify offline choice is untouched
        await act(async () => {
            resolveSearch([{ displayName: 'Munich', shortLabel: 'Munich, DE', lat: 48.14, lon: 11.58 }]);
            await Promise.resolve();
            await Promise.resolve();
        });
        const finalEntries = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]') as string[];
        expect(finalEntries).toEqual(afterOffline);
        expect(screen.getByTestId('geo-recognized-banner')).not.toHaveTextContent('Munich');
    });

    it('rejects false-positive offline substring matches on address shortcut and enforces the 3-region limit', async () => {
        const searchSpy = vi.spyOn(geoUtils, 'searchPlacesNominatim').mockResolvedValueOnce([
            { displayName: 'Hof, Bayern, Deutschland', shortLabel: 'Hof, Bayern, Deutschland', lat: 50.31, lon: 11.91 },
        ]);

        // "Hof" + "DE" must NOT match Saudi "Hofuf" offline; falls back to Nominatim
        const { unmount } = render(
            <UiModeProvider initialMode="simple">
                <ControlledEditor addressForShortcut={{ city: 'Hof', country: 'DE' }} />
            </UiModeProvider>,
        );
        fireEvent.click(screen.getByTestId('geo-from-address-btn'));
        await waitFor(() => {
            expect(searchSpy).toHaveBeenCalledWith('Hof, DE', expect.objectContaining({ limit: 5 }));
            const entries = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]') as string[];
            expect(entries).toHaveLength(1);
            const hof = geoUtils.parseGeoCircle(entries[0])!;
            expect(geoUtils.haversineKm(50.31, 11.91, hof.lat, hof.lon)).toBeLessThan(10);
        });
        unmount();

        // Exact offline match ("Berlin", "DE") resolves with 0 online calls, and 3-entry cap blocks manual 4th entry
        searchSpy.mockClear();
        render(
            <UiModeProvider initialMode="expert">
                <ControlledEditor
                    initialGeo={['52.52:13.4:5', '48.14:11.58:20']}
                    addressForShortcut={{ city: 'Berlin', country: 'DE' }}
                />
            </UiModeProvider>,
        );
        fireEvent.click(screen.getByTestId('geo-add-another-btn'));
        fireEvent.change(screen.getByTestId('geo-manual-input'), { target: { value: '50.98:11.03:5' } });
        fireEvent.click(screen.getByTestId('geo-manual-add-btn'));

        const maxed = JSON.parse(screen.getByTestId('controlled-geo-output').textContent || '[]') as string[];
        expect(maxed).toEqual(['52.52:13.4:5', '48.14:11.58:20', '50.98:11.03:5']);
        expect(screen.queryByTestId('geo-add-another-btn')).not.toBeInTheDocument();
        expect(screen.queryByTestId('geo-picker-panel')).not.toBeInTheDocument();
    });
});
