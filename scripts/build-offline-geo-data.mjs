#!/usr/bin/env node
// One-time / reproducible generator for compact offline SVG map & city lookup assets.
// Source: Natural Earth (Public Domain) via nvkelso/natural-earth-vector.

import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.resolve(__dirname, '../src/assets/geo');

const COUNTRIES_URL =
  'https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_110m_admin_0_countries.geojson';
const CITIES_URL =
  'https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_10m_populated_places_simple.geojson';

function round1(v) {
  return Math.round(v * 10) / 10;
}

function round2(v) {
  return Math.round(v * 100) / 100;
}

function sqDistPointToSeg(p, a, b) {
  let x = a[0];
  let y = a[1];
  let dx = b[0] - x;
  let dy = b[1] - y;
  if (dx !== 0 || dy !== 0) {
    const t = ((p[0] - x) * dx + (p[1] - y) * dy) / (dx * dx + dy * dy);
    if (t > 1) {
      x = b[0];
      y = b[1];
    } else if (t > 0) {
      x += dx * t;
      y += dy * t;
    }
  }
  dx = p[0] - x;
  dy = p[1] - y;
  return dx * dx + dy * dy;
}

function simplifyRing(ring, sqTol) {
  if (ring.length <= 4) return ring;
  const keep = new Uint8Array(ring.length);
  keep[0] = 1;
  keep[ring.length - 1] = 1;

  const stack = [[0, ring.length - 1]];
  while (stack.length > 0) {
    const [first, last] = stack.pop();
    let maxDist = 0;
    let maxIdx = -1;
    for (let i = first + 1; i < last; i++) {
      const d = sqDistPointToSeg(ring[i], ring[first], ring[last]);
      if (d > maxDist) {
        maxDist = d;
        maxIdx = i;
      }
    }
    if (maxDist > sqTol && maxIdx !== -1) {
      keep[maxIdx] = 1;
      stack.push([first, maxIdx], [maxIdx, last]);
    }
  }

  const out = [];
  for (let i = 0; i < ring.length; i++) {
    if (keep[i]) out.push(ring[i]);
  }
  return out;
}

async function fetchJson(url) {
  const res = await fetch(url, { signal: AbortSignal.timeout(30_000) });
  if (!res.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${res.status}`);
  }
  return res.json();
}

async function main() {
  await fs.mkdir(OUT_DIR, { recursive: true });

  console.log('Fetching Natural Earth 110m countries & 10m populated places...');
  const [countriesGeo, placesGeo] = await Promise.all([
    fetchJson(COUNTRIES_URL),
    fetchJson(CITIES_URL),
  ]);

  // 1. Build compact world-borders.json: flat rings [[lon1, lat1, lon2, lat2, ...], ...]
  const rings = [];
  const sqTol = 0.18 * 0.18;
  for (const feat of countriesGeo.features || []) {
    const geom = feat.geometry;
    if (!geom) continue;
    // Skip tiny Antarctic slivers below -62 deg to save bytes without losing inhabited lands
    const iso = feat.properties?.ISO_A2;
    if (iso === 'AQ') continue;

    const polyList =
      geom.type === 'Polygon'
        ? [geom.coordinates]
        : geom.type === 'MultiPolygon'
          ? geom.coordinates
          : [];

    for (const poly of polyList) {
      const outer = poly[0];
      if (!Array.isArray(outer) || outer.length < 4) continue;
      const simplified = simplifyRing(outer, sqTol);
      if (simplified.length < 4) continue;
      const flat = [];
      for (const pt of simplified) {
        flat.push(round1(pt[0]), round1(pt[1]));
      }
      rings.push(flat);
    }
  }

  const bordersPayload = {
    source: 'Natural Earth 1:110m Admin 0 Countries (Public Domain)',
    rings,
  };
  const bordersJson = JSON.stringify(bordersPayload);
  await fs.writeFile(path.join(OUT_DIR, 'world-borders.json'), bordersJson, 'utf8');

  // 2. Build compact world-cities.json: [name, iso2, lat, lon, tier]
  // tier: 1 = major world/national hub, 2 = regional city, 3 = secondary regional center
  const seenKey = new Set();
  const rawCities = [];

  for (const feat of placesGeo.features || []) {
    const p = feat.properties || {};
    const coords = feat.geometry?.coordinates;
    if (!Array.isArray(coords) || coords.length < 2) continue;

    const name = String(p.name || p.NAME || '').trim();
    const iso2 = String(p.iso_a2 || p.ISO_A2 || '').trim().toUpperCase();
    const pop = Number(p.pop_max ?? p.POP_MAX ?? 0);
    const scalerank = Number(p.scalerank ?? p.SCALERANK ?? 10);
    const featureCla = String(p.featurecla || '');
    if (!name || !Number.isFinite(coords[0]) || !Number.isFinite(coords[1])) continue;

    const lon = round2(coords[0]);
    const lat = round2(coords[1]);
    const isCapital = featureCla.includes('Admin-0 capital');
    const score = (isCapital ? 2_000_000 : 0) + pop + Math.max(0, 10 - scalerank) * 50_000;

    rawCities.push({ name, iso2: iso2.length === 2 ? iso2 : '', lat, lon, pop, scalerank, score, isCapital });
  }

  rawCities.sort((a, b) => b.score - a.score);

  // Spatial-diversity first pass: guarantee regional coverage per ~0.8° cell worldwide
  // (avoids megacity suburbs crowding out regional hubs like Erfurt, Innsbruck, Galway, etc.)
  const cellBest = new Map();
  for (const c of rawCities) {
    const cellKey = `${Math.round(c.lat / 0.8)}|${Math.round(c.lon / 0.8)}`;
    if (!cellBest.has(cellKey)) {
      cellBest.set(cellKey, c);
    }
  }
  const diverseOrdered = [
    ...Array.from(cellBest.values()).sort((a, b) => b.score - a.score),
    ...rawCities,
  ];

  const cities = [];
  const TARGET_CITIES = 2400;
  for (const c of diverseOrdered) {
    const dedup = `${c.name.toLowerCase()}|${c.iso2}`;
    if (seenKey.has(dedup)) continue;
    seenKey.add(dedup);

    let tier = 3;
    if (c.isCapital || c.pop >= 1_000_000 || c.scalerank <= 3) {
      tier = 1;
    } else if (c.pop >= 250_000 || c.scalerank <= 6) {
      tier = 2;
    }
    cities.push([c.name, c.iso2, c.lat, c.lon, tier]);
    if (cities.length >= TARGET_CITIES) break;
  }

  const citiesPayload = {
    source: 'Natural Earth 1:10m Populated Places (Public Domain)',
    cities,
  };
  const citiesJson = JSON.stringify(citiesPayload);
  await fs.writeFile(path.join(OUT_DIR, 'world-cities.json'), citiesJson, 'utf8');

  const totalBytes = Buffer.byteLength(bordersJson) + Buffer.byteLength(citiesJson);
  console.log(
    `Generated world-borders.json (${(Buffer.byteLength(bordersJson) / 1024).toFixed(1)} KB, ${rings.length} rings) + ` +
      `world-cities.json (${(Buffer.byteLength(citiesJson) / 1024).toFixed(1)} KB, ${cities.length} cities) = ${(totalBytes / 1024).toFixed(1)} KB total.`
  );
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
