// src/utils/geoUtils.ts

import { Address } from "../types";

/**
 * Tries to extract coordinates (lat, lon) from various map URL formats
 * (e.g. Google Maps, OpenStreetMap).
 * Returns string "lat, lon" or null if no pattern is matched.
 */
export function extractCoordinatesFromUrl(url: string): string | null {
    if (!url) return null;

    // Pattern for typical lat/lon coordinate formats in URLs
    // Google Maps: /@51.1656,10.4515,14z or ?q=51.1656,10.4515
    // OpenStreetMap: #map=16/51.1600/10.4500
    // general query params: lat=51.1656&lon=10.4515 or q=51.1656,10.4515

    // Match @lat,lon
    const atPattern = /@(-?\d+\.\d+),(-?\d+\.\d+)/;
    const matchAt = url.match(atPattern);
    if (matchAt) {
        const lat = parseFloat(matchAt[1]);
        const lon = parseFloat(matchAt[2]);
        if (isValidCoordinate(lat, lon)) return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
    }

    // Match #map=zoom/lat/lon
    const osmPattern = /#map=\d+\/(-?\d+\.\d+)\/(-?\d+\.\d+)/;
    const matchOsm = url.match(osmPattern);
    if (matchOsm) {
        const lat = parseFloat(matchOsm[1]);
        const lon = parseFloat(matchOsm[2]);
        if (isValidCoordinate(lat, lon)) return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
    }

    // Match query parameters like ?lat=xxx&lon=yyy or &lat=xxx&lon=yyy
    const latParam = url.match(/[?&]lat=(-?\d+\.\d+)/);
    const lonParam = url.match(/[?&]lon=(-?\d+\.\d+)/);
    if (latParam && lonParam) {
        const lat = parseFloat(latParam[1]);
        const lon = parseFloat(lonParam[1]);
        if (isValidCoordinate(lat, lon)) return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
    }

    // Match query parameters like q=lat,lon
    const qParam = url.match(/[?&]q=(-?\d+\.\d+),(-?\d+\.\d+)/);
    if (qParam) {
        const lat = parseFloat(qParam[1]);
        const lon = parseFloat(qParam[2]);
        if (isValidCoordinate(lat, lon)) return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
    }

    return null;
}

function isValidCoordinate(lat: number, lon: number): boolean {
    return lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180;
}

/**
 * Normalizes a coordinate string into "latitude, longitude" format.
 * Supports various separators like ",", ";", " ", and trims whitespace.
 * Also supports map URLs by extracting coordinates from them.
 * Returns null if the input cannot be parsed into valid coordinates.
 */
export function normalizeCoordinates(input: string): string | null {
    if (!input || input.trim() === "") return null;

    // Check if it's a URL or contains domain patterns, and try to extract coordinates
    if (input.includes("http://") || input.includes("https://") || input.includes("www.") || input.includes("maps")) {
        const extracted = extractCoordinatesFromUrl(input);
        if (extracted) return extracted;
    }

    // Replace common separators with spaces to make splitting easier
    const cleaned = input.replace(/[,;]/g, " ").trim();
    
    // Split by one or more spaces
    const parts = cleaned.split(/\s+/);
    
    if (parts.length < 2) return null;

    const lat = parseFloat(parts[0]);
    const lon = parseFloat(parts[1]);

    if (isNaN(lat) || isNaN(lon)) return null;

    if (!isValidCoordinate(lat, lon)) {
        return null;
    }

    // Format to 6 decimal places for high precision but clean look
    return `${lat.toFixed(6)}, ${lon.toFixed(6)}`;
}

export type CoordinatePrecision = 2 | 3 | 4;

/**
 * Rounds coordinate string to the specified decimal precision.
 * Precision: 2 = ~1 km city district, 3 = ~100 m neighborhood, 4 = ~10 m exact.
 */
export function roundCoordinates(input: string, decimals: CoordinatePrecision = 2): string | null {
    const normalized = normalizeCoordinates(input);
    if (!normalized) return null;
    const parts = normalized.split(',').map((s) => s.trim());
    if (parts.length < 2) return null;
    const lat = parseFloat(parts[0]);
    const lon = parseFloat(parts[1]);
    if (isNaN(lat) || isNaN(lon)) return null;
    return `${lat.toFixed(decimals)}, ${lon.toFixed(decimals)}`;
}

/**
 * Calculates the Haversine distance in kilometers between two "lat, lon" strings.
 * Returns null if either coordinate string is missing or invalid.
 */
export function calculateDistanceKm(coordsA?: string | null, coordsB?: string | null): number | null {
    if (!coordsA || !coordsB) return null;
    const normA = normalizeCoordinates(coordsA);
    const normB = normalizeCoordinates(coordsB);
    if (!normA || !normB) return null;

    const partsA = normA.split(',').map((s) => s.trim());
    const partsB = normB.split(',').map((s) => s.trim());
    if (partsA.length < 2 || partsB.length < 2) return null;

    const lat1 = parseFloat(partsA[0]);
    const lon1 = parseFloat(partsA[1]);
    const lat2 = parseFloat(partsB[0]);
    const lon2 = parseFloat(partsB[1]);

    if (isNaN(lat1) || isNaN(lon1) || isNaN(lat2) || isNaN(lon2)) return null;

    const R = 6371; // Earth radius in km
    const dLat = ((lat2 - lat1) * Math.PI) / 180;
    const dLon = ((lon2 - lon1) * Math.PI) / 180;
    const a =
        Math.sin(dLat / 2) * Math.sin(dLat / 2) +
        Math.cos((lat1 * Math.PI) / 180) *
            Math.cos((lat2 * Math.PI) / 180) *
            Math.sin(dLon / 2) *
            Math.sin(dLon / 2);
    const c = 2 * Math.atan2(Math.sqrt(a), Math.sqrt(1 - a));
    return R * c;
}

export const MAX_GEO_ENTRIES = 3;
export const GEOHASH_REGEX = /^[0-9bcdefghjkmnpqrstuvwxyz]{2,5}$/;
const GEOHASH_BASE32 = "0123456789bcdefghjkmnpqrstuvwxyz";

export function isValidGeohash(value: string): boolean {
    return GEOHASH_REGEX.test(value);
}

export function normalizeGeoList(list?: readonly string[] | null): string[] {
    if (!list || !Array.isArray(list)) return [];
    const seen = new Set<string>();
    const out: string[] = [];
    for (const raw of list) {
        if (typeof raw !== "string") continue;
        const normalized = raw.trim().toLowerCase();
        if (!GEOHASH_REGEX.test(normalized) || seen.has(normalized)) continue;
        seen.add(normalized);
        out.push(normalized);
        if (out.length >= MAX_GEO_ENTRIES) break;
    }
    return out;
}

export function encodeGeohash(lat: number, lon: number, precision: 2 | 3 | 4 | 5 = 4): string {
    let latMin = -90.0;
    let latMax = 90.0;
    let lonMin = -180.0;
    let lonMax = 180.0;
    let isLon = true;
    let bit = 0;
    let ch = 0;
    let hash = "";

    const clampedLat = Math.max(-90, Math.min(90, lat));
    const wrappedLon = ((((lon + 180) % 360) + 360) % 360) - 180;

    while (hash.length < precision) {
        if (isLon) {
            const mid = (lonMin + lonMax) / 2;
            if (wrappedLon >= mid) {
                ch = (ch << 1) | 1;
                lonMin = mid;
            } else {
                ch = ch << 1;
                lonMax = mid;
            }
        } else {
            const mid = (latMin + latMax) / 2;
            if (clampedLat >= mid) {
                ch = (ch << 1) | 1;
                latMin = mid;
            } else {
                ch = ch << 1;
                latMax = mid;
            }
        }
        isLon = !isLon;
        bit++;
        if (bit === 5) {
            hash += GEOHASH_BASE32[ch];
            bit = 0;
            ch = 0;
        }
    }
    return hash;
}

export function decodeGeohash(hash: string): { lat: number; lon: number; radiusKm: number } | null {
    const clean = hash.trim().toLowerCase();
    if (!GEOHASH_REGEX.test(clean)) return null;
    let latMin = -90.0;
    let latMax = 90.0;
    let lonMin = -180.0;
    let lonMax = 180.0;
    let isLon = true;

    for (const c of clean) {
        const cd = GEOHASH_BASE32.indexOf(c);
        if (cd < 0) return null;
        for (let bit = 4; bit >= 0; bit--) {
            const mask = 1 << bit;
            if (isLon) {
                const mid = (lonMin + lonMax) / 2;
                if ((cd & mask) !== 0) lonMin = mid;
                else lonMax = mid;
            } else {
                const mid = (latMin + latMax) / 2;
                if ((cd & mask) !== 0) latMin = mid;
                else latMax = mid;
            }
            isLon = !isLon;
        }
    }

    const lat = (latMin + latMax) / 2;
    const lon = (lonMin + lonMax) / 2;
    const dLatKm = ((latMax - latMin) * Math.PI * 6371) / 180;
    const dLonKm = (((lonMax - lonMin) * Math.PI * 6371) / 180) * Math.cos((lat * Math.PI) / 180);
    const radiusKm = 0.5 * Math.hypot(dLatKm, dLonKm);
    return { lat, lon, radiusKm };
}

export function coordsStringToGeohash(
    coords?: string | null,
    precision: 2 | 3 | 4 | 5 = 4
): string | null {
    if (!coords) return null;
    const norm = normalizeCoordinates(coords);
    if (!norm) return null;
    const parts = norm.split(",").map((s) => parseFloat(s.trim()));
    if (parts.length < 2 || Number.isNaN(parts[0]) || Number.isNaN(parts[1])) return null;
    return encodeGeohash(parts[0], parts[1], precision);
}

/**
 * Checks if a string has a valid coordinate format without fully normalizing it yet.
 */
export function isValidCoordinateString(input: string): boolean {
    return normalizeCoordinates(input) !== null;
}

export interface GeocodeAddressOptions {
    coarseOnly?: boolean;
}

/**
 * Geocodes an Address object using OpenStreetMap Nominatim.
 * Returns coordinates as a "lat, lon" string or throws an error.
 * When `coarseOnly` is true (default for `decimals <= 2`), street and house number
 * are omitted so only city, zip code and country leave the device.
 */
export async function geocodeAddress(
    address: Address,
    decimals: number = 6,
    options?: GeocodeAddressOptions,
): Promise<string> {
    const coarseOnly = options?.coarseOnly ?? decimals <= 2;
    const parts = (coarseOnly
        ? [address.city, address.zipCode, address.country]
        : [address.street, address.houseNumber, address.city, address.zipCode, address.country]
    ).map(p => p?.trim()).filter(Boolean);

    if (parts.length === 0) {
        throw new Error("Address is empty");
    }

    const query = encodeURIComponent(parts.join(", "));
    const response = await fetch(`https://nominatim.openstreetmap.org/search?q=${query}&format=json&limit=1`, {
        headers: {
            "User-Agent": "HumanMoneyWalletApp/1.0"
        }
    });

    if (!response.ok) {
        throw new Error(`Geocoding server responded with status: ${response.status}`);
    }

    const data = await response.json();
    if (data && data.length > 0) {
        const lat = parseFloat(data[0].lat);
        const lon = parseFloat(data[0].lon);
        if (isValidCoordinate(lat, lon)) {
            return `${lat.toFixed(decimals)}, ${lon.toFixed(decimals)}`;
        }
    }

    throw new Error("No coordinates found for this address");
}

/**
 * Gets the current device GPS location using the HTML5 Geolocation API.
 * Returns coordinates as a "lat, lon" string or throws an error.
 */
export function getCurrentLocation(decimals: number = 6): Promise<string> {
    return new Promise((resolve, reject) => {
        if (!navigator.geolocation) {
            reject(new Error("GPS Geolocation is not supported by your device/browser"));
            return;
        }

        navigator.geolocation.getCurrentPosition(
            (position) => {
                const lat = position.coords.latitude;
                const lon = position.coords.longitude;
                if (isValidCoordinate(lat, lon)) {
                    resolve(`${lat.toFixed(decimals)}, ${lon.toFixed(decimals)}`);
                } else {
                    reject(new Error("Received invalid coordinates from GPS"));
                }
            },
            (error) => {
                let msg = "Could not retrieve GPS location";
                if (error.code === error.PERMISSION_DENIED) {
                    msg = "Location permission denied";
                } else if (error.code === error.POSITION_UNAVAILABLE) {
                    msg = "Location information is unavailable";
                } else if (error.code === error.TIMEOUT) {
                    msg = "Location request timed out";
                }
                reject(new Error(msg));
            },
            { enableHighAccuracy: true, timeout: 8000 }
        );
    });
}
