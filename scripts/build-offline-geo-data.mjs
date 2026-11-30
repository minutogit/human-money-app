#!/usr/bin/env node
// One-time / reproducible generator for compact offline SVG map & city lookup assets.
// Sources:
// - Natural Earth 1:50m Admin 0 Countries (Public Domain) via nvkelso/natural-earth-vector.
// - GeoNames cities15000 (CC-BY 4.0, https://www.geonames.org).

import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.resolve(__dirname, '../src/assets/geo');

const COUNTRIES_URL =
  'https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_50m_admin_0_countries.geojson';
const CITIES_ZIP_URL = 'https://download.geonames.org/export/dump/cities15000.zip';

const SKIP_FEATURE_CODES = new Set(['PPLX', 'PPLQ', 'PPLH']);

// Localized DACH / European display names for GeoNames English exonyms.
// When overridden, the original GeoNames English name is kept as a search alias.
const DISPLAY_NAME_OVERRIDES = new Map([
  ['DE|Munich', 'München'],
  ['DE|Cologne', 'Köln'],
  ['DE|Nuremberg', 'Nürnberg'],
  ['DE|Hanover', 'Hannover'],
  ['DE|Brunswick', 'Braunschweig'],
  ['DE|Constance', 'Konstanz'],
  ['DE|Aix-la-Chapelle', 'Aachen'],
  ['DE|Frankfort on the Main', 'Frankfurt am Main'],
  ['AT|Vienna', 'Wien'],
  ['CH|Zurich', 'Zürich'],
  ['CH|Geneva', 'Genève'],
  ['CH|Lucerne', 'Luzern'],
  ['CH|Basle', 'Basel'],
  ['DK|Copenhagen', 'København'],
  ['CZ|Prague', 'Praha'],
  ['PL|Warsaw', 'Warszawa'],
  ['PL|Krakow', 'Kraków'],
  ['IT|Rome', 'Roma'],
  ['IT|Milan', 'Milano'],
  ['IT|Naples', 'Napoli'],
  ['IT|Turin', 'Torino'],
  ['IT|Florence', 'Firenze'],
  ['IT|Venice', 'Venezia'],
  ['IT|Genoa', 'Genova'],
  ['ES|Seville', 'Sevilla'],
  ['PT|Lisbon', 'Lisboa'],
  ['BE|Brussels', 'Bruxelles'],
  ['BE|Antwerp', 'Antwerpen'],
  ['BE|Ghent', 'Gent'],
  ['BE|Bruges', 'Brugge'],
]);

// Reverse/native-to-alias lookup for cities where GeoNames already uses the native name.
const NATIVE_SEARCH_ALIASES = new Map([
  ['DE|Köln', 'Cologne'],
  ['DE|Hannover', 'Hanover'],
  ['DE|Braunschweig', 'Brunswick'],
  ['DE|Konstanz', 'Constance'],
  ['DE|Aachen', 'Aix-la-Chapelle'],
  ['CH|Luzern', 'Lucerne'],
  ['CH|Basel', 'Basle'],
  ['BE|Antwerpen', 'Antwerp'],
  ['BE|Gent', 'Ghent'],
  ['BE|Brugge', 'Bruges'],
  ['IT|Roma', 'Rome'],
  ['IT|Milano', 'Milan'],
  ['IT|Napoli', 'Naples'],
  ['IT|Torino', 'Turin'],
  ['IT|Firenze', 'Florence'],
  ['IT|Venezia', 'Venice'],
  ['IT|Genova', 'Genoa'],
  ['ES|Sevilla', 'Seville'],
  ['PT|Lisboa', 'Lisbon'],
  ['CZ|Praha', 'Prague'],
  ['PL|Warszawa', 'Warsaw'],
  ['PL|Kraków', 'Krakow'],
]);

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
  const res = await fetch(url, { signal: AbortSignal.timeout(45_000) });
  if (!res.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${res.status}`);
  }
  return res.json();
}

async function fetchBuffer(url) {
  const res = await fetch(url, { signal: AbortSignal.timeout(60_000) });
  if (!res.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${res.status}`);
  }
  const ab = await res.arrayBuffer();
  return Buffer.from(ab);
}

/**
 * Extracts a named entry from a ZIP buffer using Central Directory metadata (handles data descriptors).
 */
function extractZipTextEntry(zipBuf, targetFilename) {
  const minEocdOffset = Math.max(0, zipBuf.length - 65_557);
  let eocdOffset = -1;
  for (let i = zipBuf.length - 22; i >= minEocdOffset; i--) {
    if (zipBuf.readUInt32LE(i) === 0x06054b50 && i + 22 + zipBuf.readUInt16LE(i + 20) === zipBuf.length) {
      eocdOffset = i;
      break;
    }
  }
  if (eocdOffset === -1) {
    throw new Error('ZIP End-of-Central-Directory signature not found');
  }

  const cdEntries = zipBuf.readUInt16LE(eocdOffset + 10);
  let cdOffset = zipBuf.readUInt32LE(eocdOffset + 16);

  for (let idx = 0; idx < cdEntries; idx++) {
    if (zipBuf.readUInt32LE(cdOffset) !== 0x02014b50) {
      throw new Error(`Invalid ZIP central directory signature at offset ${cdOffset}`);
    }
    const method = zipBuf.readUInt16LE(cdOffset + 10);
    const compressedSize = zipBuf.readUInt32LE(cdOffset + 20);
    const nameLen = zipBuf.readUInt16LE(cdOffset + 28);
    const extraLen = zipBuf.readUInt16LE(cdOffset + 30);
    const commentLen = zipBuf.readUInt16LE(cdOffset + 32);
    const localHeaderOffset = zipBuf.readUInt32LE(cdOffset + 42);
    const entryName = zipBuf.toString('utf8', cdOffset + 46, cdOffset + 46 + nameLen);

    if (entryName === targetFilename) {
      if (zipBuf.readUInt32LE(localHeaderOffset) !== 0x04034b50) {
        throw new Error(`Invalid ZIP local header signature at offset ${localHeaderOffset}`);
      }
      const localNameLen = zipBuf.readUInt16LE(localHeaderOffset + 26);
      const localExtraLen = zipBuf.readUInt16LE(localHeaderOffset + 28);
      const dataStart = localHeaderOffset + 30 + localNameLen + localExtraLen;
      if (dataStart + compressedSize > zipBuf.length) {
        throw new Error(`ZIP entry ${entryName} truncated beyond archive bounds`);
      }
      const compressedSlice = zipBuf.subarray(dataStart, dataStart + compressedSize);

      if (method === 0) {
        return compressedSlice.toString('utf8');
      }
      if (method === 8) {
        return zlib.inflateRawSync(compressedSlice).toString('utf8');
      }
      throw new Error(`Unsupported ZIP compression method ${method} for ${entryName}`);
    }

    cdOffset += 46 + nameLen + extraLen + commentLen;
  }

  throw new Error(`Entry ${targetFilename} not found in ZIP archive`);
}

function buildWorldBorders(countriesGeo) {
  const rings = [];
  const sqTol = 0.06 * 0.06;
  for (const feat of countriesGeo.features || []) {
    const geom = feat.geometry;
    if (!geom) continue;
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
  return rings;
}

function buildWorldCities(tsvText) {
  const rawCities = [];
  const lines = tsvText.split('\n');

  for (const line of lines) {
    if (!line) continue;
    const cols = line.split('\t');
    if (cols.length < 15) continue;

    const rawName = (cols[1] || '').trim();
    const lat = Number(cols[4]);
    const lon = Number(cols[5]);
    const featureClass = (cols[6] || '').trim();
    const featureCode = (cols[7] || '').trim();
    const iso2 = (cols[8] || '').trim().toUpperCase();
    const pop = Number(cols[14] || 0);

    if (featureClass !== 'P' || SKIP_FEATURE_CODES.has(featureCode)) continue;
    if (!rawName || !Number.isFinite(lat) || !Number.isFinite(lon)) continue;
    if (lat < -90 || lat > 90 || lon < -180 || lon > 180) continue;

    const overrideKey = `${iso2}|${rawName}`;
    const overrideName = DISPLAY_NAME_OVERRIDES.get(overrideKey);
    const displayName = overrideName || rawName;
    const alias =
      overrideName && overrideName !== rawName
        ? rawName
        : NATIVE_SEARCH_ALIASES.get(`${iso2}|${displayName}`);

    const isCapital = featureCode === 'PPLC';
    let tier = 4;
    if (isCapital || pop >= 1_000_000) {
      tier = 1;
    } else if (pop >= 250_000) {
      tier = 2;
    } else if (pop >= 50_000) {
      tier = 3;
    }

    const score = (isCapital ? 5_000_000 : 0) + (Number.isFinite(pop) ? pop : 0);
    rawCities.push({
      name: displayName,
      iso2: iso2.length === 2 ? iso2 : '',
      lat: round2(lat),
      lon: round2(lon),
      tier,
      alias,
      score,
    });
  }

  // Sort by priority score so capitals and larger cities win deduplication and appear first
  rawCities.sort((a, b) => b.score - a.score || a.tier - b.tier || a.name.localeCompare(b.name));

  const seenKey = new Set();
  const cities = [];
  for (const c of rawCities) {
    const dedup = `${c.name.toLowerCase()}|${c.iso2}`;
    if (seenKey.has(dedup)) continue;
    seenKey.add(dedup);

    const row = [c.name, c.iso2, c.lat, c.lon, c.tier];
    if (c.alias) {
      row.push(c.alias);
    }
    cities.push(row);
  }
  return cities;
}

function assertPlausibleDataset(rings, cities) {
  if (rings.length < 100) {
    throw new Error(`Implausible border ring count: ${rings.length} (expected >= 100)`);
  }
  if (cities.length < 20_000) {
    throw new Error(`Implausible city count: ${cities.length} (expected >= 20,000)`);
  }
  const deCount = cities.filter((c) => c[1] === 'DE').length;
  if (deCount < 600) {
    throw new Error(`Implausible DE city count: ${deCount} (expected >= 600)`);
  }

  const requiredCities = [
    ['Berlin', 'DE'],
    ['München', 'DE'],
    ['Köln', 'DE'],
    ['Nürnberg', 'DE'],
    ['Erfurt', 'DE'],
    ['Weimar', 'DE'],
    ['Sömmerda', 'DE'],
    ['Wien', 'AT'],
    ['Zürich', 'CH'],
  ];
  const index = new Set(cities.map((c) => `${c[0]}|${c[1]}`));
  for (const [name, iso2] of requiredCities) {
    if (!index.has(`${name}|${iso2}`)) {
      throw new Error(`Plausibility check failed: missing required city ${name} (${iso2})`);
    }
  }
  return { deCount };
}

async function main() {
  await fs.mkdir(OUT_DIR, { recursive: true });

  console.log('Fetching Natural Earth 1:50m countries & GeoNames cities15000...');
  const [countriesGeo, citiesZipBuf] = await Promise.all([
    fetchJson(COUNTRIES_URL),
    fetchBuffer(CITIES_ZIP_URL),
  ]);

  const citiesTsv = extractZipTextEntry(citiesZipBuf, 'cities15000.txt');
  const rings = buildWorldBorders(countriesGeo);
  const cities = buildWorldCities(citiesTsv);
  const { deCount } = assertPlausibleDataset(rings, cities);

  const bordersPayload = {
    source: 'Natural Earth 1:50m Admin 0 Countries (Public Domain)',
    rings,
  };
  const citiesPayload = {
    source: 'GeoNames cities15000 (CC-BY 4.0, https://www.geonames.org)',
    cities,
  };

  const bordersJson = JSON.stringify(bordersPayload);
  const citiesJson = JSON.stringify(citiesPayload);

  await Promise.all([
    fs.writeFile(path.join(OUT_DIR, 'world-borders.json'), bordersJson, 'utf8'),
    fs.writeFile(path.join(OUT_DIR, 'world-cities.json'), citiesJson, 'utf8'),
  ]);

  const totalBytes = Buffer.byteLength(bordersJson) + Buffer.byteLength(citiesJson);
  const totalGzipBytes =
    zlib.gzipSync(Buffer.from(bordersJson, 'utf8')).length +
    zlib.gzipSync(Buffer.from(citiesJson, 'utf8')).length;
  console.log(
    `Generated world-borders.json (${(Buffer.byteLength(bordersJson) / 1024).toFixed(1)} KB, ${rings.length} rings) + ` +
      `world-cities.json (${(Buffer.byteLength(citiesJson) / 1024).toFixed(1)} KB, ${cities.length} cities, DE=${deCount}) = ` +
      `${(totalBytes / 1024).toFixed(1)} KB raw / ${(totalGzipBytes / 1024).toFixed(1)} KB gzipped.`
  );
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
