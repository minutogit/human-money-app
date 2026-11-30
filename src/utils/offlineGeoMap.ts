// src/utils/offlineGeoMap.ts
import type { TFunction } from "i18next";
import worldBordersData from "../assets/geo/world-borders.json";
import worldCitiesData from "../assets/geo/world-cities.json";
import { GeoCircle, haversineKm, parseGeoCircle } from "./geoUtils";

const EARTH_RADIUS_KM = 6_371.0;

export const MIN_ZOOM_LAT_SPAN = 0.06;
export const MAX_ZOOM_LAT_SPAN = 140;

export interface OfflineCity {
    name: string;
    countryCode: string;
    lat: number;
    lon: number;
    tier: 1 | 2 | 3 | 4;
    alias?: string;
}

interface IndexedOfflineCity {
    city: OfflineCity;
    normName: string;
    normAlias: string;
}

export interface OfflineCityMatch extends OfflineCity {
    distanceKm: number;
}

export interface GeoViewport {
    latMin: number;
    latMax: number;
    lonMin: number;
    lonMax: number;
    centerLat: number;
    centerLon: number;
}

export interface ProjectedCity {
    city: OfflineCity;
    x: number;
    y: number;
}

export interface GeoViewportProjection {
    viewport: GeoViewport;
    width: number;
    height: number;
    project: (lat: number, lon: number) => [number, number];
    kmToPx: (km: number) => number;
    scaleBarKm: number;
}

function normalizeSearchToken(value: string): string {
    return value
        .normalize("NFD")
        .replace(/[\u0300-\u036f]/g, "")
        .toLowerCase()
        .trim();
}

function parseTier(raw: string | number | undefined): 1 | 2 | 3 | 4 {
    if (raw === 1 || raw === 2 || raw === 3 || raw === 4) {
        return raw;
    }
    return 4;
}

let cachedIndexedCities: IndexedOfflineCity[] | null = null;
function getIndexedOfflineCities(): IndexedOfflineCity[] {
    if (cachedIndexedCities) return cachedIndexedCities;
    cachedIndexedCities = (
        (worldCitiesData as { cities?: Array<Array<string | number>> }).cities || []
    ).map((row) => {
        const name = String(row[0] ?? "");
        const alias = row.length > 5 && row[5] ? String(row[5]) : undefined;
        const city: OfflineCity = {
            name,
            countryCode: String(row[1] ?? ""),
            lat: Number(row[2] ?? 0),
            lon: Number(row[3] ?? 0),
            tier: parseTier(row[4]),
            ...(alias ? { alias } : {}),
        };
        return {
            city,
            normName: normalizeSearchToken(name),
            normAlias: alias ? normalizeSearchToken(alias) : "",
        };
    });
    return cachedIndexedCities;
}

interface BorderRing {
    coords: number[];
    minLon: number;
    maxLon: number;
    minLat: number;
    maxLat: number;
}

let cachedBorderRings: BorderRing[] | null = null;
function getOfflineBorderRings(): BorderRing[] {
    if (cachedBorderRings) return cachedBorderRings;
    cachedBorderRings = ((worldBordersData as { rings: number[][] }).rings || []).map((coords) => {
        let minLon = Infinity;
        let maxLon = -Infinity;
        let minLat = Infinity;
        let maxLat = -Infinity;
        for (let i = 0; i + 1 < coords.length; i += 2) {
            const lon = coords[i];
            const lat = coords[i + 1];
            if (lon < minLon) minLon = lon;
            if (lon > maxLon) maxLon = lon;
            if (lat < minLat) minLat = lat;
            if (lat > maxLat) maxLat = lat;
        }
        return { coords, minLon, maxLon, minLat, maxLat };
    });
    return cachedBorderRings;
}

/**
 * Searches the bundled ~30,800 world cities completely offline (< 1 ms, 0 network requests).
 */
export function searchOfflineCities(query: string, limit: number = 5): OfflineCity[] {
    const q = normalizeSearchToken(query);
    if (q.length < 2) return [];

    const scored: Array<{ city: OfflineCity; rank: number }> = [];
    for (const entry of getIndexedOfflineCities()) {
        const { city, normName, normAlias } = entry;
        if (normName === q || (normAlias !== "" && normAlias === q)) {
            scored.push({ city, rank: city.tier });
        } else if (normName.startsWith(q) || (normAlias !== "" && normAlias.startsWith(q))) {
            scored.push({ city, rank: 10 + city.tier });
        } else if (normName.includes(q) || (normAlias !== "" && normAlias.includes(q))) {
            scored.push({ city, rank: 30 + city.tier });
        }
    }

    scored.sort(
        (a, b) =>
            a.rank - b.rank ||
            a.city.tier - b.city.tier ||
            a.city.name.localeCompare(b.city.name),
    );
    return scored.slice(0, Math.max(1, limit)).map((entry) => entry.city);
}

/**
 * Returns an offline city only when `cityQuery` matches an exact normalized city name or alias uniquely
 * (optionally constrained to a 2-letter ISO country code). Substring matches and ambiguous names
 * return `null` so the caller can fall back to explicit online disambiguation.
 */
export function findUniqueExactOfflineCity(cityQuery: string, countryFilter?: string): OfflineCity | null {
    const q = normalizeSearchToken(cityQuery);
    if (!q) return null;

    let matches = getIndexedOfflineCities()
        .filter((entry) => entry.normName === q || (entry.normAlias !== "" && entry.normAlias === q))
        .map((entry) => entry.city);

    const trimmedCountry = countryFilter?.trim();
    if (trimmedCountry) {
        const cc = trimmedCountry.toUpperCase();
        if (cc.length !== 2) {
            return null;
        }
        matches = matches.filter((city) => city.countryCode.toUpperCase() === cc);
    }

    return matches.length === 1 ? matches[0] : null;
}

/**
 * Shifts `lon` by multiples of 360° to lie within `[-180, 180]` of `refLon`.
 */
export function unwrapLonNear(lon: number, refLon: number): number {
    let shifted = lon;
    while (shifted - refLon > 180) shifted -= 360;
    while (shifted - refLon < -180) shifted += 360;
    return shifted;
}

/**
 * Shifts `lon` by multiples of 360° so it falls near the viewport center across the antimeridian.
 */
export function unwrapLonForViewport(lon: number, vp: GeoViewport): number {
    return unwrapLonNear(lon, vp.centerLon);
}

function clampLatWindow(
    centerLat: number,
    latSpan: number,
    minSpan: number = MIN_ZOOM_LAT_SPAN,
): { latMin: number; latMax: number; centerLat: number } {
    const span = Math.min(180, Math.max(minSpan, latSpan));
    let latMin = centerLat - span / 2;
    let latMax = centerLat + span / 2;
    if (latMax > 90) {
        latMax = 90;
        latMin = Math.max(-90, 90 - span);
    }
    if (latMin < -90) {
        latMin = -90;
        latMax = Math.min(90, -90 + span);
    }
    return { latMin, latMax, centerLat: (latMin + latMax) / 2 };
}

/**
 * Finds the closest offline reference city to `(lat, lon)` for human-readable labels,
 * using an antimeridian-safe latitude bounding-box pre-filter.
 */
export function findNearestOfflineCity(lat: number, lon: number): OfflineCityMatch | null {
    const cities = getIndexedOfflineCities();
    if (!Number.isFinite(lat) || !Number.isFinite(lon) || cities.length === 0) {
        return null;
    }
    let bestCity: OfflineCity | null = null;
    let bestDist = Infinity;
    let bestDegLat = Infinity;

    for (const { city } of cities) {
        if (Math.abs(city.lat - lat) > bestDegLat) {
            continue;
        }
        const dist = haversineKm(lat, lon, city.lat, city.lon);
        if (dist < bestDist) {
            bestDist = dist;
            bestCity = city;
            bestDegLat = dist / 111.0 + 0.05;
        }
    }
    return bestCity ? { ...bestCity, distanceKm: bestDist } : null;
}

/**
 * Formats a canonical `GeoCircle` (or string) into a readable chip label using offline city lookup.
 */
export function formatGeoChipLabel(circleOrRaw: GeoCircle | string, t?: TFunction): string {
    const circle = typeof circleOrRaw === "string" ? parseGeoCircle(circleOrRaw) : circleOrRaw;
    if (!circle) {
        return typeof circleOrRaw === "string" ? circleOrRaw : "";
    }
    const nearest = findNearestOfflineCity(circle.lat, circle.lon);
    if (nearest && nearest.distanceKm <= 160) {
        return t
            ? t("profile.geo.areaLabel", "Raum {{city}} (~{{radius}} km)", {
                  city: nearest.name,
                  radius: circle.radiusKm,
              })
            : `Raum ${nearest.name} (~${circle.radiusKm} km)`;
    }
    return t
        ? t("profile.geo.coordsAreaLabel", "{{lat}}, {{lon}} (~{{radius}} km)", {
              lat: circle.lat,
              lon: circle.lon,
              radius: circle.radiusKm,
          })
        : `${circle.lat}, ${circle.lon} (~${circle.radiusKm} km)`;
}

function chooseNiceScaleKm(targetKm: number): number {
    const candidates = [1, 2, 5, 10, 20, 50, 100, 200, 300, 500, 1000];
    let best = candidates[0];
    let bestDiff = Infinity;
    for (const c of candidates) {
        const diff = Math.abs(c - targetKm);
        if (diff < bestDiff) {
            bestDiff = diff;
            best = c;
        }
    }
    return best;
}

/**
 * Computes an aspect-balanced, radius-aware geographic viewport around 1..3 active circles (and optional ephemeral anchor(s)).
 */
export function computeViewportForCircles(
    circles: readonly GeoCircle[],
    anchorOrAnchors?: { lat: number; lon: number } | ReadonlyArray<{ lat: number; lon: number } | null> | null,
    aspectRatio: number = 640 / 235,
): GeoViewport {
    const rawAnchors: ReadonlyArray<{ lat: number; lon: number } | null | undefined> = Array.isArray(anchorOrAnchors)
        ? anchorOrAnchors
        : [anchorOrAnchors as { lat: number; lon: number } | null | undefined];
    const validAnchors = rawAnchors.filter(
        (a): a is { lat: number; lon: number } =>
            Boolean(a && Number.isFinite(a.lat) && Number.isFinite(a.lon)),
    );

    if (circles.length === 0) {
        const lat = validAnchors[0]?.lat ?? 51.1;
        const lon = validAnchors[0]?.lon ?? 10.9;
        const clamped = clampLatWindow(lat, 7.0, MIN_ZOOM_LAT_SPAN);
        return {
            latMin: clamped.latMin,
            latMax: clamped.latMax,
            lonMin: lon - 6.5,
            lonMax: lon + 6.5,
            centerLat: clamped.centerLat,
            centerLon: lon,
        };
    }

    const minRadiusKm = Math.min(...circles.map((c) => c.radiusKm));
    const minLatSpan = Math.max(0.18, Math.min(1.1, (minRadiusKm * 5.2) / 111.32));

    let latMin = Infinity;
    let latMax = -Infinity;
    let lonMin = Infinity;
    let lonMax = -Infinity;
    const refLon = circles[0].lon;

    for (const c of circles) {
        const cosLat = Math.max(0.2, Math.cos((c.lat * Math.PI) / 180));
        const dLat = (c.radiusKm / 111.32) * 1.45;
        const dLon = (c.radiusKm / (111.32 * cosLat)) * 1.45;
        const uLon = unwrapLonNear(c.lon, refLon);
        latMin = Math.min(latMin, c.lat - dLat);
        latMax = Math.max(latMax, c.lat + dLat);
        lonMin = Math.min(lonMin, uLon - dLon);
        lonMax = Math.max(lonMax, uLon + dLon);
    }

    const anchorPadLat = Math.min(0.15, minLatSpan * 0.25);
    for (const anchor of validAnchors) {
        const cosAnchor = Math.max(0.2, Math.cos((anchor.lat * Math.PI) / 180));
        const anchorPadLon = anchorPadLat / cosAnchor;
        const uLon = unwrapLonNear(anchor.lon, refLon);
        latMin = Math.min(latMin, anchor.lat - anchorPadLat);
        latMax = Math.max(latMax, anchor.lat + anchorPadLat);
        lonMin = Math.min(lonMin, uLon - anchorPadLon);
        lonMax = Math.max(lonMax, uLon + anchorPadLon);
    }

    const rawCenterLat = (latMin + latMax) / 2;
    const centerLon = (lonMin + lonMax) / 2;
    const cosCenter = Math.max(0.2, Math.cos((rawCenterLat * Math.PI) / 180));

    let latSpan = Math.max(minLatSpan, latMax - latMin);
    let lonSpan = Math.max(minLatSpan * (aspectRatio / cosCenter), lonMax - lonMin);

    const neededLonSpan = (latSpan * aspectRatio) / cosCenter;
    if (lonSpan < neededLonSpan) {
        lonSpan = neededLonSpan;
    } else {
        latSpan = Math.max(latSpan, (lonSpan * cosCenter) / aspectRatio);
    }

    const clampedLat = clampLatWindow(rawCenterLat, latSpan, minLatSpan);
    return {
        latMin: clampedLat.latMin,
        latMax: clampedLat.latMax,
        lonMin: centerLon - lonSpan / 2,
        lonMax: centerLon + lonSpan / 2,
        centerLat: clampedLat.centerLat,
        centerLon,
    };
}

/**
 * Scales a viewport around its center by `zoomFactor` (`> 1` zooms in, `< 1` zooms out),
 * clamped safely to `[MIN_ZOOM_LAT_SPAN, MAX_ZOOM_LAT_SPAN]` and `[-90, 90]` polar bounds.
 */
export function zoomGeoViewport(
    baseViewport: GeoViewport,
    zoomFactor: number,
    aspectRatio?: number,
): GeoViewport {
    if (!Number.isFinite(zoomFactor) || zoomFactor <= 0) {
        return baseViewport;
    }
    const baseLatSpan = Math.max(MIN_ZOOM_LAT_SPAN, baseViewport.latMax - baseViewport.latMin);
    const cosBase = Math.max(0.2, Math.cos((baseViewport.centerLat * Math.PI) / 180));
    const effAspect =
        aspectRatio && Number.isFinite(aspectRatio) && aspectRatio > 0
            ? aspectRatio
            : ((baseViewport.lonMax - baseViewport.lonMin) * cosBase) / baseLatSpan;

    const targetLatSpan = Math.max(
        MIN_ZOOM_LAT_SPAN,
        Math.min(MAX_ZOOM_LAT_SPAN, baseLatSpan / zoomFactor),
    );
    let targetCenterLat = baseViewport.centerLat;
    if (baseViewport.latMax >= 90 - 1e-6 && baseViewport.latMin > -90 + 1e-6) {
        targetCenterLat = 90 - targetLatSpan / 2;
    } else if (baseViewport.latMin <= -90 + 1e-6 && baseViewport.latMax < 90 - 1e-6) {
        targetCenterLat = -90 + targetLatSpan / 2;
    }
    const clampedLat = clampLatWindow(targetCenterLat, targetLatSpan, MIN_ZOOM_LAT_SPAN);
    const cosCenter = Math.max(0.2, Math.cos((clampedLat.centerLat * Math.PI) / 180));
    const lonSpan = Math.min(360, ((clampedLat.latMax - clampedLat.latMin) * effAspect) / cosCenter);

    return {
        latMin: clampedLat.latMin,
        latMax: clampedLat.latMax,
        lonMin: baseViewport.centerLon - lonSpan / 2,
        lonMax: baseViewport.centerLon + lonSpan / 2,
        centerLat: clampedLat.centerLat,
        centerLon: baseViewport.centerLon,
    };
}

/**
 * Creates a `cos(centerLat)`-corrected projection so geographic circles render circular on screen.
 */
export function projectGeoViewport(
    vp: GeoViewport,
    width: number = 640,
    height: number = 235,
): GeoViewportProjection {
    const cosLat = Math.max(0.2, Math.cos((vp.centerLat * Math.PI) / 180));
    const rawW = Math.max(0.01, (vp.lonMax - vp.lonMin) * cosLat);
    const rawH = Math.max(0.01, vp.latMax - vp.latMin);
    const padX = 14;
    const padY = 12;
    const scale = Math.min((width - padX * 2) / rawW, (height - padY * 2) / rawH);
    const offsetX = (width - rawW * scale) / 2;
    const offsetY = (height - rawH * scale) / 2;

    const project = (lat: number, lon: number): [number, number] => {
        const x = offsetX + (lon - vp.lonMin) * cosLat * scale;
        const y = offsetY + (vp.latMax - lat) * scale;
        return [x, y];
    };

    const kmToPx = (km: number): number => {
        const degLat = (km * 180) / (Math.PI * EARTH_RADIUS_KM);
        return degLat * scale;
    };

    const pxPerKm = Math.max(0.0001, kmToPx(1));
    const targetScaleKm = 90 / pxPerKm;
    const scaleBarKm = chooseNiceScaleKm(targetScaleKm);

    return {
        viewport: vp,
        width,
        height,
        project,
        kmToPx,
        scaleBarKm,
    };
}

/**
 * Returns simplified Natural Earth SVG paths for land polygons intersecting the viewport.
 */
export function getVisibleWorldBorderPaths(
    vp: GeoViewport,
    project: (lat: number, lon: number) => [number, number],
): string[] {
    const paths: string[] = [];
    const pad = Math.min(2.0, Math.max(0.35, (vp.latMax - vp.latMin) * 0.25));

    // Also include shifted +/-360° copies when viewport crosses antimeridian
    const lonShifts = [0];
    if (vp.lonMin < -180) lonShifts.push(-360);
    if (vp.lonMax > 180) lonShifts.push(360);

    for (const shift of lonShifts) {
        for (const ring of getOfflineBorderRings()) {
            if (
                ring.maxLat < vp.latMin - pad ||
                ring.minLat > vp.latMax + pad ||
                ring.maxLon + shift < vp.lonMin - pad ||
                ring.minLon + shift > vp.lonMax + pad
            ) {
                continue;
            }
            const parts: string[] = [];
            for (let i = 0; i + 1 < ring.coords.length; i += 2) {
                const [x, y] = project(ring.coords[i + 1], ring.coords[i] + shift);
                parts.push(`${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`);
            }
            if (parts.length > 2) {
                paths.push(`${parts.join(" ")} Z`);
            }
        }
    }
    return paths;
}

/**
 * Returns collision-filtered offline reference cities inside the viewport across 4 detail tiers.
 */
export function getVisibleOfflineCities(
    proj: GeoViewportProjection,
    maxLabels: number = 14,
): ProjectedCity[] {
    const { viewport: vp, project, width, height } = proj;
    const latSpan = vp.latMax - vp.latMin;
    const maxAllowedTier = latSpan > 18 ? 1 : latSpan > 5.5 ? 2 : latSpan > 1.5 ? 3 : 4;

    const candidates: ProjectedCity[] = [];
    for (const { city } of getIndexedOfflineCities()) {
        if (city.tier > maxAllowedTier) continue;
        if (city.lat < vp.latMin || city.lat > vp.latMax) continue;

        let lon = city.lon;
        if (lon < vp.lonMin && lon + 360 <= vp.lonMax) lon += 360;
        if (lon > vp.lonMax && lon - 360 >= vp.lonMin) lon -= 360;
        if (lon < vp.lonMin || lon > vp.lonMax) continue;

        const [x, y] = project(city.lat, lon);
        if (x < 24 || x > width - 30 || y < 18 || y > height - 18) continue;
        candidates.push({ city, x, y });
    }

    candidates.sort((a, b) => a.city.tier - b.city.tier);

    const accepted: ProjectedCity[] = [];
    for (const item of candidates) {
        const collides = accepted.some(
            (existing) => Math.abs(existing.x - item.x) < 68 && Math.abs(existing.y - item.y) < 16,
        );
        if (!collides) {
            accepted.push(item);
            if (accepted.length >= maxLabels) break;
        }
    }
    return accepted;
}
