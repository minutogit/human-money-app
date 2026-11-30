import { describe, it, expect } from "vitest";
import {
    computeViewportForCircles,
    findNearestOfflineCity,
    findUniqueExactOfflineCity,
    formatGeoChipLabel,
    getVisibleOfflineCities,
    getVisibleWorldBorderPaths,
    projectGeoViewport,
    searchOfflineCities,
    unwrapLonForViewport,
} from "../offlineGeoMap";

describe("offlineGeoMap", () => {
    it("searches world cities offline without network requests and supports diacritic-insensitive matching", () => {
        const erfurt = searchOfflineCities("erfurt", 5);
        expect(erfurt.length).toBeGreaterThanOrEqual(1);
        expect(erfurt[0].name).toBe("Erfurt");
        expect(erfurt[0].countryCode).toBe("DE");

        const nurnberg = searchOfflineCities("nurnberg", 5);
        expect(nurnberg.some((c) => c.name === "Nürnberg")).toBe(true);

        expect(searchOfflineCities("a", 5)).toEqual([]);
    });

    it("finds nearest offline city and formats readable labels for Gebesee and Munich", () => {
        const nearestGebesee = findNearestOfflineCity(51.11, 10.93);
        expect(nearestGebesee).not.toBeNull();
        expect(nearestGebesee!.name).toBe("Erfurt");
        expect(nearestGebesee!.distanceKm).toBeLessThan(25);

        expect(formatGeoChipLabel("51.11:10.93:5")).toBe("Raum Erfurt (~5 km)");
        // Mid-Atlantic point far from any city falls back to coordinates
        expect(formatGeoChipLabel("30:-40:20")).toBe("30, -40 (~20 km)");
    });

    it("projects circular viewports, land border paths, and collision-free city labels", () => {
        const vp = computeViewportForCircles([{ lat: 51.11, lon: 10.93, radiusKm: 80 }]);
        expect(vp.latMin).toBeLessThan(50.2);
        expect(vp.latMax).toBeGreaterThan(52.0);

        const proj = projectGeoViewport(vp, 640, 230);
        expect(proj.kmToPx(80)).toBeGreaterThan(20);
        expect(proj.scaleBarKm).toBeGreaterThanOrEqual(5);

        const borders = getVisibleWorldBorderPaths(vp, proj.project);
        expect(borders.length).toBeGreaterThan(0);

        const cities = getVisibleOfflineCities(proj, 14);
        expect(cities.length).toBeGreaterThan(0);
        // Verify collision suppression invariant: no two visible labels closer than 68x16 px
        for (let i = 0; i < cities.length; i++) {
            for (let j = i + 1; j < cities.length; j++) {
                const tooClose =
                    Math.abs(cities[i].x - cities[j].x) < 68 &&
                    Math.abs(cities[i].y - cities[j].y) < 16;
                expect(tooClose).toBe(false);
            }
        }
    });

    it("keeps polar latitudes (+/-90°) inside non-inverted viewport bounds", () => {
        for (const poleLat of [90, -90]) {
            const vp = computeViewportForCircles([{ lat: poleLat, lon: 0, radiusKm: 5 }]);
            expect(vp.latMin).toBeGreaterThanOrEqual(-90);
            expect(vp.latMax).toBeLessThanOrEqual(90);
            expect(vp.latMax - vp.latMin).toBeGreaterThan(1.09);

            const proj = projectGeoViewport(vp, 640, 230);
            const [cx, cy] = proj.project(poleLat, unwrapLonForViewport(0, vp));
            expect(Number.isFinite(cx)).toBe(true);
            expect(cy).toBeGreaterThanOrEqual(0);
            expect(cy).toBeLessThanOrEqual(230);
        }

        const emptyPoleVp = computeViewportForCircles([], { lat: 90, lon: 10 });
        expect(emptyPoleVp.latMax).toBe(90);
        expect(emptyPoleVp.latMin).toBeLessThan(emptyPoleVp.latMax);
    });

    it("unwraps antimeridian (+/-180°) circles and anchors cleanly without 360° viewport explosion", () => {
        const anchor = { lat: -16.5, lon: 179.95 };
        const wrappedCircle = { lat: -16.5, lon: -179.99, radiusKm: 20 };
        const vp = computeViewportForCircles([wrappedCircle], [anchor]);
        expect(vp.lonMax - vp.lonMin).toBeLessThan(40);

        const proj = projectGeoViewport(vp, 640, 230);
        const [cx] = proj.project(wrappedCircle.lat, unwrapLonForViewport(wrappedCircle.lon, vp));
        const [ax] = proj.project(anchor.lat, unwrapLonForViewport(anchor.lon, vp));
        expect(cx).toBeGreaterThanOrEqual(0);
        expect(cx).toBeLessThanOrEqual(640);
        expect(ax).toBeGreaterThanOrEqual(0);
        expect(ax).toBeLessThanOrEqual(640);

        // Two-circle antimeridian pair (Fiji 178° and Samoa -172°) spans ~10°, never ~350°
        const pairVp = computeViewportForCircles([
            { lat: -18.14, lon: 178.44, radiusKm: 80 },
            { lat: -13.83, lon: -171.76, radiusKm: 80 },
        ]);
        expect(pairVp.lonMax - pairVp.lonMin).toBeLessThan(60);
    });

    it("matches unique exact cities offline with ISO alpha-2 country guard and rejects ambiguous substrings", () => {
        // Substring ("Hof" -> "Hofuf" in SA) must never auto-match
        expect(findUniqueExactOfflineCity("Hof", "DE")).toBeNull();
        expect(findUniqueExactOfflineCity("Hof")).toBeNull();
        // Country mismatch ("Paris" only in FR) must return null when country is US
        expect(findUniqueExactOfflineCity("Paris", "US")).toBeNull();
        // Full country name instead of alpha-2 must fall back to Nominatim
        expect(findUniqueExactOfflineCity("Berlin", "Deutschland")).toBeNull();

        const berlin = findUniqueExactOfflineCity("Berlin", "DE");
        expect(berlin).not.toBeNull();
        expect(berlin!.name).toBe("Berlin");
        expect(berlin!.countryCode).toBe("DE");
    });
});
