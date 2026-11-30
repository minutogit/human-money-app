import { describe, it, expect } from "vitest";
import {
    computeViewportForCircles,
    findNearestOfflineCity,
    findUniqueExactOfflineCity,
    formatGeoChipLabel,
    getVisibleOfflineCities,
    getVisibleWorldBorderPaths,
    MAX_ZOOM_LAT_SPAN,
    MIN_ZOOM_LAT_SPAN,
    projectGeoViewport,
    searchOfflineCities,
    unwrapLonForViewport,
    zoomGeoViewport,
} from "../offlineGeoMap";

describe("offlineGeoMap", () => {
    it("searches dense world cities and localized aliases offline without network requests", () => {
        const erfurt = searchOfflineCities("erfurt", 5);
        expect(erfurt.length).toBeGreaterThanOrEqual(1);
        expect(erfurt[0].name).toBe("Erfurt");
        expect(erfurt[0].countryCode).toBe("DE");

        const nurnberg = searchOfflineCities("nurnberg", 5);
        expect(nurnberg.some((c) => c.name === "Nürnberg")).toBe(true);

        // Localized DACH names and English aliases both resolve offline
        expect(searchOfflineCities("sommerda", 5).some((c) => c.name === "Sömmerda" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("weimar", 5).some((c) => c.name === "Weimar" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("Munich", 5).some((c) => c.name === "München" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("München", 5).some((c) => c.name === "München" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("Köln", 5).some((c) => c.name === "Köln" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("Cologne", 5).some((c) => c.name === "Köln" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("Hanover", 5).some((c) => c.name === "Hannover" && c.countryCode === "DE")).toBe(true);
        expect(searchOfflineCities("Lucerne", 5).some((c) => c.name === "Luzern" && c.countryCode === "CH")).toBe(true);
        expect(searchOfflineCities("Vienna", 5).some((c) => c.name === "Wien" && c.countryCode === "AT")).toBe(true);

        expect(searchOfflineCities("a", 5)).toEqual([]);
    });

    it("finds nearest offline city across dense dataset and formats readable labels for Gebesee", () => {
        const nearestGebesee = findNearestOfflineCity(51.11, 10.93);
        expect(nearestGebesee).not.toBeNull();
        expect(nearestGebesee!.name).toBe("Sömmerda");
        expect(nearestGebesee!.distanceKm).toBeLessThan(16);

        expect(formatGeoChipLabel("51.11:10.93:5")).toBe("Raum Sömmerda (~5 km)");
        // Mid-Atlantic point far from any city falls back to coordinates
        expect(formatGeoChipLabel("30:-40:20")).toBe("30, -40 (~20 km)");
    });

    it("uses radius-aware auto-fit for 5 km circles and zooms down to 1-2 km scale with tier-4 towns", () => {
        const vp5 = computeViewportForCircles([{ lat: 51.11, lon: 10.93, radiusKm: 5 }], undefined, 640 / 230);
        const proj5 = projectGeoViewport(vp5, 640, 230);
        // 5 km circle must NOT default to a coarse 50 km scale bar
        expect(proj5.scaleBarKm).toBeGreaterThan(0);
        expect(proj5.scaleBarKm).toBeLessThanOrEqual(10);

        const zoomedIn = zoomGeoViewport(vp5, 8, 640 / 230);
        expect(zoomedIn.latMax - zoomedIn.latMin).toBeGreaterThanOrEqual(MIN_ZOOM_LAT_SPAN - 1e-6);
        const projZoomedIn = projectGeoViewport(zoomedIn, 640, 230);
        expect(projZoomedIn.scaleBarKm).toBeGreaterThan(0);
        expect(projZoomedIn.scaleBarKm).toBeLessThanOrEqual(2);

        // Tier-4 towns appear in close-zoom viewports and are suppressed in continental viewports
        const closeCities = getVisibleOfflineCities(projectGeoViewport(vp5, 640, 230), 20);
        expect(closeCities.some((item) => item.city.tier === 4)).toBe(true);

        const zoomedOut = zoomGeoViewport(vp5, 0.001, 640 / 230);
        expect(zoomedOut.latMax - zoomedOut.latMin).toBeLessThanOrEqual(MAX_ZOOM_LAT_SPAN + 1e-6);
        const farCities = getVisibleOfflineCities(projectGeoViewport(zoomedOut, 640, 230), 20);
        expect(farCities.length).toBeGreaterThan(0);
        expect(farCities.some((item) => item.city.tier > 1)).toBe(false);

        // Invalid zoom factors return baseViewport unchanged
        expect(zoomGeoViewport(vp5, 0, 640 / 230)).toEqual(vp5);
        expect(zoomGeoViewport(vp5, -2, 640 / 230)).toEqual(vp5);
        expect(zoomGeoViewport(vp5, Number.NaN, 640 / 230)).toEqual(vp5);
        expect(zoomGeoViewport(vp5, Number.POSITIVE_INFINITY, 640 / 230)).toEqual(vp5);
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

    it("keeps polar latitudes (+/-90°) inside non-inverted viewport bounds even under extreme zoom", () => {
        for (const poleLat of [90, -90]) {
            const vp = computeViewportForCircles([{ lat: poleLat, lon: 0, radiusKm: 5 }]);
            expect(vp.latMin).toBeGreaterThanOrEqual(-90);
            expect(vp.latMax).toBeLessThanOrEqual(90);
            expect(vp.latMax - vp.latMin).toBeGreaterThanOrEqual(0.18 - 1e-6);

            const zoomedPole = zoomGeoViewport(vp, 8, 640 / 230);
            expect(zoomedPole.latMin).toBeGreaterThanOrEqual(-90);
            expect(zoomedPole.latMax).toBeLessThanOrEqual(90);
            expect(zoomedPole.latMax - zoomedPole.latMin).toBeGreaterThanOrEqual(MIN_ZOOM_LAT_SPAN - 1e-6);

            const proj = projectGeoViewport(zoomedPole, 640, 230);
            const [cx, cy] = proj.project(poleLat, unwrapLonForViewport(0, zoomedPole));
            expect(Number.isFinite(cx)).toBe(true);
            expect(cy).toBeGreaterThanOrEqual(0);
            expect(cy).toBeLessThanOrEqual(230);
        }

        const emptyPoleVp = computeViewportForCircles([], { lat: 90, lon: 10 });
        expect(emptyPoleVp.latMax).toBe(90);
        expect(emptyPoleVp.latMin).toBeLessThan(emptyPoleVp.latMax);
    });

    it("unwraps antimeridian (+/-180°) circles and anchors cleanly under zoom without 360° viewport explosion", () => {
        const anchor = { lat: -16.5, lon: 179.95 };
        const wrappedCircle = { lat: -16.5, lon: -179.99, radiusKm: 20 };
        const vp = computeViewportForCircles([wrappedCircle], [anchor]);
        expect(vp.lonMax - vp.lonMin).toBeLessThan(40);

        const zoomedIn = zoomGeoViewport(vp, 4, 640 / 230);
        expect(zoomedIn.lonMax - zoomedIn.lonMin).toBeLessThan(20);

        const proj = projectGeoViewport(zoomedIn, 640, 230);
        const [cx] = proj.project(wrappedCircle.lat, unwrapLonForViewport(wrappedCircle.lon, zoomedIn));
        const [ax] = proj.project(anchor.lat, unwrapLonForViewport(anchor.lon, zoomedIn));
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

    it("matches unique exact cities and aliases offline with ISO alpha-2 country guard and rejects ambiguous matches", () => {
        // Substring ("Berl" -> "Berlin", "Mün" -> "München") must never auto-match
        expect(findUniqueExactOfflineCity("Berl", "DE")).toBeNull();
        expect(findUniqueExactOfflineCity("Mün", "DE")).toBeNull();
        // Ambiguous multi-match cities must reject without unique disambiguation
        expect(findUniqueExactOfflineCity("Paris")).toBeNull();
        expect(findUniqueExactOfflineCity("Münster", "DE")).toBeNull();
        // Country mismatch must return null
        expect(findUniqueExactOfflineCity("München", "FR")).toBeNull();
        // Full country name instead of alpha-2 must fall back to Nominatim
        expect(findUniqueExactOfflineCity("Berlin", "Deutschland")).toBeNull();

        const parisFr = findUniqueExactOfflineCity("Paris", "FR");
        expect(parisFr).not.toBeNull();
        expect(parisFr!.countryCode).toBe("FR");

        const berlin = findUniqueExactOfflineCity("Berlin", "DE");
        expect(berlin).not.toBeNull();
        expect(berlin!.name).toBe("Berlin");
        expect(berlin!.countryCode).toBe("DE");

        // Alias match also works uniquely
        const munich = findUniqueExactOfflineCity("Munich", "DE");
        expect(munich).not.toBeNull();
        expect(munich!.name).toBe("München");
    });
});
