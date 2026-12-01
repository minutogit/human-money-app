import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import {
    applyPrivacyJitter,
    buildOsmCheckUrl,
    calculateDistanceKm,
    extractCoordinatesFromUrl,
    formatGeoCircle,
    geocodeAddress,
    getCurrentDeviceCoordinates,
    getCurrentLocation,
    isValidCoordinateString,
    isValidGeoEntry,
    normalizeCoordinates,
    normalizeGeoList,
    parseGeoCircle,
    roundCoordinates,
    searchPlacesNominatim,
} from "../geoUtils";

describe("geoUtils", () => {
    describe("extractCoordinatesFromUrl", () => {
        it("should parse Google Maps @ style URL", () => {
            const url = "https://www.google.com/maps/@51.165600,10.451500,14z";
            expect(extractCoordinatesFromUrl(url)).toBe("51.165600, 10.451500");
        });

        it("should parse Google Maps query style URL", () => {
            const url = "https://google.com/maps?q=51.165600,10.451500";
            expect(extractCoordinatesFromUrl(url)).toBe("51.165600, 10.451500");
        });

        it("should parse OpenStreetMap #map style URL", () => {
            const url = "https://www.openstreetmap.org/#map=16/51.160000/10.450000";
            expect(extractCoordinatesFromUrl(url)).toBe("51.160000, 10.450000");
        });

        it("should parse URL with lat/lon query parameters", () => {
            const url = "https://example.com/map?lat=51.165600&lon=10.451500";
            expect(extractCoordinatesFromUrl(url)).toBe("51.165600, 10.451500");
        });

        it("should return null for URLs without coordinates", () => {
            const url = "https://google.com/maps/search/restaurants";
            expect(extractCoordinatesFromUrl(url)).toBeNull();
        });
    });

    describe("normalizeCoordinates", () => {
        it("should normalize valid formats", () => {
            expect(normalizeCoordinates("51.16, 10.45")).toBe("51.160000, 10.450000");
            expect(normalizeCoordinates("51.16;10.45")).toBe("51.160000, 10.450000");
            expect(normalizeCoordinates("51.16 10.45")).toBe("51.160000, 10.450000");
        });

        it("should normalize URLs directly", () => {
            const url = "https://www.google.com/maps/@51.165600,10.451500,14z";
            expect(normalizeCoordinates(url)).toBe("51.165600, 10.451500");
        });

        it("should return null for invalid formats or ranges", () => {
            expect(normalizeCoordinates("")).toBeNull();
            expect(normalizeCoordinates("abc, def")).toBeNull();
            expect(normalizeCoordinates("95.0, 10.0")).toBeNull(); // lat > 90
            expect(normalizeCoordinates("50.0, 190.0")).toBeNull(); // lon > 180
            expect(normalizeCoordinates("50.0")).toBeNull(); // single value
        });
    });

    describe("isValidCoordinateString", () => {
        it("should validate correctly", () => {
            expect(isValidCoordinateString("51.16, 10.45")).toBe(true);
            expect(isValidCoordinateString("95.0, 10.0")).toBe(false);
        });
    });

    describe("geocodeAddress", () => {
        beforeEach(() => {
            vi.stubGlobal("fetch", vi.fn());
        });

        afterEach(() => {
            vi.restoreAllMocks();
        });

        it("should throw if address is empty", async () => {
            await expect(geocodeAddress({})).rejects.toThrow("Address is empty");
        });

        it("should geocode address successfully", async () => {
            const mockResponse = [
                {
                    lat: "52.520008",
                    lon: "13.404954"
                }
            ];

            vi.mocked(fetch).mockResolvedValueOnce({
                ok: true,
                json: async () => mockResponse
            } as Response);

            const result = await geocodeAddress({ city: "Berlin", country: "Germany" });
            expect(result).toBe("52.520008, 13.404954");
            expect(fetch).toHaveBeenCalledWith(
                expect.stringContaining("https://nominatim.openstreetmap.org/search?q=Berlin%2C%20Germany"),
                expect.any(Object)
            );
        });

        it("should omit street and houseNumber in coarse mode (decimals <= 2)", async () => {
            vi.mocked(fetch).mockResolvedValueOnce({
                ok: true,
                json: async () => [{ lat: "52.520008", lon: "13.404954" }],
            } as Response);

            const result = await geocodeAddress(
                {
                    street: "Geheimweg",
                    houseNumber: "99",
                    zipCode: "10117",
                    city: "Berlin",
                    country: "Germany",
                },
                2,
            );
            expect(result).toBe("52.52, 13.40");
            const calledUrl = String(vi.mocked(fetch).mock.calls[0][0]);
            expect(calledUrl).not.toContain("Geheimweg");
            expect(calledUrl).not.toContain("99");
            expect(calledUrl).toContain("Berlin");
            expect(calledUrl).toContain("10117");
        });

        it("should include street and houseNumber in precise mode (decimals = 6)", async () => {
            vi.mocked(fetch).mockResolvedValueOnce({
                ok: true,
                json: async () => [{ lat: "52.520008", lon: "13.404954" }],
            } as Response);

            const result = await geocodeAddress(
                {
                    street: "Unter den Linden",
                    houseNumber: "1",
                    zipCode: "10117",
                    city: "Berlin",
                    country: "Germany",
                },
                6,
            );
            expect(result).toBe("52.520008, 13.404954");
            const calledUrl = String(vi.mocked(fetch).mock.calls[0][0]);
            expect(calledUrl).toContain("Unter%20den%20Linden");
            expect(calledUrl).toContain("10117");
        });

        it("should throw if no coordinates found", async () => {
            vi.mocked(fetch).mockResolvedValueOnce({
                ok: true,
                json: async () => []
            } as Response);

            await expect(geocodeAddress({ city: "NonexistentCity" })).rejects.toThrow(
                "No coordinates found for this address"
            );
        });

        it("should reject non-OK HTTP responses and honor explicit coarseOnly option", async () => {
            vi.mocked(fetch).mockResolvedValueOnce({
                ok: false,
                status: 503,
            } as Response);

            await expect(geocodeAddress({ city: "Berlin" })).rejects.toThrow(
                "Geocoding server responded with status: 503"
            );

            vi.mocked(fetch).mockResolvedValueOnce({
                ok: true,
                json: async () => [{ lat: "52.520008", lon: "13.404954" }],
            } as Response);

            const result = await geocodeAddress(
                {
                    street: "Geheimweg",
                    houseNumber: "99",
                    zipCode: "10117",
                    city: "Berlin",
                    country: "Germany",
                },
                6,
                { coarseOnly: true },
            );
            expect(result).toBe("52.520008, 13.404954");
            const calledUrl = String(vi.mocked(fetch).mock.calls[1][0]);
            expect(calledUrl).not.toContain("Geheimweg");
            expect(calledUrl).not.toContain("99");
        });
    });

    describe("getCurrentLocation", () => {
        beforeEach(() => {
            vi.stubGlobal("navigator", {
                geolocation: {
                    getCurrentPosition: vi.fn()
                }
            });
        });

        afterEach(() => {
            vi.unstubAllGlobals();
        });

        it("should retrieve GPS coordinates", async () => {
            vi.mocked(navigator.geolocation.getCurrentPosition).mockImplementation((success) => {
                success({
                    coords: {
                        latitude: 52.52,
                        longitude: 13.40,
                        accuracy: 0,
                        altitude: null,
                        altitudeAccuracy: null,
                        heading: null,
                        speed: null
                    } as unknown as GeolocationCoordinates,
                    timestamp: Date.now()
                } as unknown as GeolocationPosition);
            });

            const result = await getCurrentLocation();
            expect(result).toBe("52.520000, 13.400000");
        });

        it("should throw if geolocation is not supported", async () => {
            vi.stubGlobal("navigator", {});

            await expect(getCurrentLocation()).rejects.toThrow(
                "GPS Geolocation is not supported by your device/browser"
            );
        });

        it("should handle permission denied error", async () => {
            vi.mocked(navigator.geolocation.getCurrentPosition).mockImplementation((_success, error) => {
                if (error) {
                    error({
                        code: 1, // PERMISSION_DENIED
                        message: "Location permission denied",
                        PERMISSION_DENIED: 1,
                        POSITION_UNAVAILABLE: 2,
                        TIMEOUT: 3
                    });
                }
            });

            await expect(getCurrentLocation()).rejects.toThrow("Location permission denied");
        });

        it("should surface unavailable, timeout, and out-of-range GPS errors", async () => {
            vi.mocked(navigator.geolocation.getCurrentPosition).mockImplementationOnce((_success, error) => {
                error?.({
                    code: 2,
                    message: "unavailable",
                    PERMISSION_DENIED: 1,
                    POSITION_UNAVAILABLE: 2,
                    TIMEOUT: 3,
                });
            });
            await expect(getCurrentLocation()).rejects.toThrow("Location information is unavailable");

            vi.mocked(navigator.geolocation.getCurrentPosition).mockImplementationOnce((_success, error) => {
                error?.({
                    code: 3,
                    message: "timeout",
                    PERMISSION_DENIED: 1,
                    POSITION_UNAVAILABLE: 2,
                    TIMEOUT: 3,
                });
            });
            await expect(getCurrentLocation()).rejects.toThrow("Location request timed out");

            vi.mocked(navigator.geolocation.getCurrentPosition).mockImplementationOnce((success) => {
                success({
                    coords: {
                        latitude: 999,
                        longitude: 13.4,
                        accuracy: 0,
                        altitude: null,
                        altitudeAccuracy: null,
                        heading: null,
                        speed: null,
                    } as unknown as GeolocationCoordinates,
                    timestamp: Date.now(),
                } as unknown as GeolocationPosition);
            });
            await expect(getCurrentLocation()).rejects.toThrow("Received invalid coordinates from GPS");
        });
    });

    describe("roundCoordinates", () => {
        it("should round to 2 decimals by default (~1 km precision)", () => {
            expect(roundCoordinates("52.520008, 13.404954")).toBe("52.52, 13.40");
            expect(roundCoordinates("52.520008, 13.404954", 2)).toBe("52.52, 13.40");
        });

        it("should round to 3 decimals (~100 m neighborhood precision)", () => {
            expect(roundCoordinates("52.520008, 13.404954", 3)).toBe("52.520, 13.405");
        });

        it("should round to 4 decimals (~10 m exact precision)", () => {
            expect(roundCoordinates("52.520008, 13.404954", 4)).toBe("52.5200, 13.4050");
        });

        it("should return null for invalid coordinates", () => {
            expect(roundCoordinates("")).toBeNull();
            expect(roundCoordinates("invalid coords")).toBeNull();
            expect(roundCoordinates("100.0, 200.0")).toBeNull();
        });
    });

    describe("calculateDistanceKm", () => {
        it("should calculate distance correctly between two known locations (Berlin to Munich)", () => {
            // Berlin: 52.5200, 13.4050; Munich: 48.1371, 11.5761
            const dist = calculateDistanceKm("52.5200, 13.4050", "48.1371, 11.5761");
            expect(typeof dist).toBe("number");
            const distanceKm = dist as number;
            // Distance is approx 504 km
            expect(distanceKm).toBeGreaterThan(500);
            expect(distanceKm).toBeLessThan(510);
        });

        it("should return 0 for identical coordinates", () => {
            const dist = calculateDistanceKm("52.52, 13.40", "52.52, 13.40");
            expect(dist).toBeCloseTo(0, 1);
        });

        it("should return null if either coordinate string is missing or invalid", () => {
            expect(calculateDistanceKm(null, "52.52, 13.40")).toBeNull();
            expect(calculateDistanceKm("52.52, 13.40", undefined)).toBeNull();
            expect(calculateDistanceKm("invalid", "52.52, 13.40")).toBeNull();
            expect(calculateDistanceKm("52.52, 13.40", "invalid")).toBeNull();
        });
    });

    describe("canonical geo circles, privacy jitter, OSM URL, and Nominatim disambiguation", () => {
        it("validates strictly canonical lat:lon:radius_km strings with 100% Rust parity", () => {
            expect(isValidGeoEntry("51.11:10.95:5")).toBe(true);
            expect(isValidGeoEntry("-33.87:151.21:20")).toBe(true);
            expect(isValidGeoEntry("0:0:1")).toBe(true);
            expect(isValidGeoEntry("90:180:500")).toBe(true);
            expect(isValidGeoEntry("-90:-0.05:1")).toBe(true);

            // Rejects geohashes, trailing zeros, -0, leading zeros, +, 3 decimals, -180 lon, out-of-range radius
            expect(isValidGeoEntry("u1pf")).toBe(false);
            expect(isValidGeoEntry("51.10:10.90:5")).toBe(false);
            expect(isValidGeoEntry("51.0:10:5")).toBe(false);
            expect(isValidGeoEntry("-0:10:5")).toBe(false);
            expect(isValidGeoEntry("-0.00:10:5")).toBe(false);
            expect(isValidGeoEntry("051.1:10:5")).toBe(false);
            expect(isValidGeoEntry("+51.1:10:5")).toBe(false);
            expect(isValidGeoEntry("51.111:10.95:5")).toBe(false);
            expect(isValidGeoEntry("51.1:-180:5")).toBe(false);
            expect(isValidGeoEntry("51.1:10.9:0")).toBe(false);
            expect(isValidGeoEntry("51.1:10.9:501")).toBe(false);
            expect(isValidGeoEntry("51.1:10.9:05")).toBe(false);
            expect(isValidGeoEntry("51.1:10.9:5:1")).toBe(false);
            expect(isValidGeoEntry(".5:10:5")).toBe(false);
            expect(isValidGeoEntry("51.:10:5")).toBe(false);

            const parsed = parseGeoCircle("51.11:10.95:5");
            expect(parsed).toEqual({ lat: 51.11, lon: 10.95, radiusKm: 5 });
        });

        it("formats canonical circles with -0 -> 0 and -180 -> 180 normalization", () => {
            expect(formatGeoCircle(-0.001, -180, 20)).toBe("0:180:20");
            expect(formatGeoCircle(51.1001, 10.9001, 5)).toBe("51.1:10.9:5");
            expect(formatGeoCircle(51.11, 10.93, 0)).toBeNull();
            expect(formatGeoCircle(51.11, 10.93, 501)).toBeNull();
            expect(formatGeoCircle(51.11, 10.93, 5.5)).toBeNull();
            expect(formatGeoCircle(Number.NaN, 10.93, 5)).toBeNull();
        });

        it("normalizes geo lists by trimming, deduplicating, filtering invalid tokens, and capping at 3", () => {
            expect(
                normalizeGeoList([
                    " 51.11:10.95:5 ",
                    "51.11:10.95:5",
                    "u1pf",
                    "51.10:10.95:5",
                    "52.52:13.4:20",
                    "48.14:11.58:80",
                    "50.11:8.68:300",
                ]),
            ).toEqual(["51.11:10.95:5", "52.52:13.4:20", "48.14:11.58:80"]);
            expect(normalizeGeoList(null)).toEqual([]);
        });

        it("applies deterministic non-zero CSPRNG privacy jitter within <= 0.5 * R, wraps antimeridian, and throws without CSPRNG", () => {
            const getRandomSpy = vi
                .spyOn(globalThis.crypto, "getRandomValues")
                .mockImplementation(<T extends ArrayBufferView | null>(arr: T): T => {
                    if (arr instanceof Uint32Array) {
                        // u ~= 0.75 -> offset ~= 0.5 * R * sqrt(0.75), v = 0.25 -> due east
                        arr[0] = 0xc000_0000;
                        arr[1] = 0x4000_0000;
                    }
                    return arr;
                });
            try {
                const jittered = applyPrivacyJitter(51.11, 10.93, 20);
                const dist = calculateDistanceKm("51.11, 10.93", `${jittered.lat}, ${jittered.lon}`);
                expect(dist).not.toBeNull();
                // 0.5 * 20 * sqrt(0.75) ~= 8.66 km, well above 0 (would fail a no-op stub) and <= 10 km + rounding
                expect(dist!).toBeGreaterThan(5);
                expect(dist!).toBeLessThanOrEqual(0.5 * 20 + 1.6);

                // Antimeridian wraparound when jittering east from +179.99°
                const wrapped = applyPrivacyJitter(-16.5, 179.99, 20);
                expect(wrapped.lon).toBeGreaterThan(-180);
                expect(wrapped.lon).toBeLessThan(-179);
            } finally {
                getRandomSpy.mockRestore();
            }

            vi.stubGlobal("crypto", undefined);
            try {
                expect(() => applyPrivacyJitter(51.11, 10.93, 5)).toThrow(
                    "Secure random generator unavailable",
                );
            } finally {
                vi.unstubAllGlobals();
            }
        });

        it("builds OSM check URLs with radius-appropriate zoom levels", () => {
            expect(buildOsmCheckUrl({ lat: 51.11, lon: 10.93, radiusKm: 5 })).toBe(
                "https://www.openstreetmap.org/#map=12/51.11/10.93",
            );
            expect(buildOsmCheckUrl({ lat: 51.1, lon: 10.9, radiusKm: 20 })).toBe(
                "https://www.openstreetmap.org/#map=10/51.1/10.9",
            );
            expect(buildOsmCheckUrl({ lat: 51, lon: 11, radiusKm: 80 })).toBe(
                "https://www.openstreetmap.org/#map=8/51/11",
            );
            expect(buildOsmCheckUrl({ lat: 51, lon: 11, radiusKm: 300 })).toBe(
                "https://www.openstreetmap.org/#map=6/51/11",
            );
        });

        it("queries Nominatim with limit=5, addressdetails=1, without User-Agent, and surfaces 429/error/aborted states", async () => {
            vi.stubGlobal(
                "fetch",
                vi.fn().mockResolvedValueOnce({
                    ok: true,
                    status: 200,
                    json: async () => [
                        {
                            lat: "51.1139",
                            lon: "10.9347",
                            display_name: "Gebesee, Sömmerda, Thüringen, Deutschland",
                            address: { town: "Gebesee", state: "Thüringen", country: "Deutschland" },
                        },
                        {
                            lat: "51.1140",
                            lon: "10.9348",
                            display_name: "Duplicate same spot",
                            address: { town: "Gebesee", state: "Thüringen", country: "Deutschland" },
                        },
                        {
                            lat: "49.12",
                            lon: "8.92",
                            display_name: "Neustadt, Baden-Württemberg, Deutschland",
                            address: { town: "Neustadt", state: "Baden-Württemberg", country: "Deutschland" },
                        },
                    ],
                } as Response),
            );
            try {
                const results = await searchPlacesNominatim("Gebesee", { language: "de", limit: 5 });
                expect(results).toHaveLength(2);
                expect(results[0].shortLabel).toBe("Gebesee, Thüringen, Deutschland");
                const [calledUrl, init] = vi.mocked(fetch).mock.calls[0];
                expect(String(calledUrl)).toContain("limit=5");
                expect(String(calledUrl)).toContain("addressdetails=1");
                expect(String(calledUrl)).toContain("accept-language=de");
                expect((init as RequestInit)?.headers).toBeUndefined();
            } finally {
                vi.unstubAllGlobals();
            }
        });

        it("rejects empty queries, handles Nominatim 429/500/non-array responses, and forwards AbortSignal", async () => {
            await expect(searchPlacesNominatim("   ")).rejects.toThrow("Address is empty");

            vi.stubGlobal(
                "fetch",
                vi
                    .fn()
                    .mockResolvedValueOnce({ ok: false, status: 429 } as Response)
                    .mockResolvedValueOnce({ ok: false, status: 503 } as Response)
                    .mockResolvedValueOnce({
                        ok: true,
                        status: 200,
                        json: async () => ({ error: "unexpected" }),
                    } as Response)
                    .mockImplementationOnce((_url: string, init?: RequestInit) => {
                        if (init?.signal?.aborted) {
                            return Promise.reject(new DOMException("Aborted", "AbortError"));
                        }
                        return Promise.resolve({ ok: true, status: 200, json: async () => [] } as Response);
                    }),
            );
            try {
                await expect(searchPlacesNominatim("Berlin")).rejects.toThrow(
                    "Geocoding rate limit reached. Please try again in a moment.",
                );
                await expect(searchPlacesNominatim("Berlin")).rejects.toThrow(
                    "Geocoding server responded with status: 503",
                );
                await expect(searchPlacesNominatim("Berlin")).resolves.toEqual([]);

                const controller = new AbortController();
                controller.abort();
                await expect(searchPlacesNominatim("Berlin", { signal: controller.signal })).rejects.toThrow(
                    "Aborted",
                );
            } finally {
                vi.unstubAllGlobals();
            }
        });

        it("requests coarse low-power geolocation via getCurrentDeviceCoordinates", async () => {
            const getCurrentPosition = vi.fn((success: PositionCallback) => {
                success({
                    coords: {
                        latitude: 51.1139,
                        longitude: 10.9347,
                        accuracy: 250,
                        altitude: null,
                        altitudeAccuracy: null,
                        heading: null,
                        speed: null,
                    } as unknown as GeolocationCoordinates,
                    timestamp: Date.now(),
                } as unknown as GeolocationPosition);
            });
            vi.stubGlobal("navigator", { geolocation: { getCurrentPosition } });
            try {
                const coords = await getCurrentDeviceCoordinates();
                expect(coords).toEqual({ lat: 51.1139, lon: 10.9347 });
                expect(getCurrentPosition).toHaveBeenCalledWith(
                    expect.any(Function),
                    expect.any(Function),
                    expect.objectContaining({
                        enableHighAccuracy: false,
                        timeout: 20000,
                        maximumAge: 300000,
                    }),
                );
            } finally {
                vi.unstubAllGlobals();
            }
        });
    });
});
