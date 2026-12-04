#!/usr/bin/env node
/**
 * Zero-dependency offline release signing & verification CLI for `humoco-release-manifest.json`.
 *
 * Subcommands:
 *   generate-key    --out <key.json> --key-id <release-v1|backup-v1> [--passphrase <pw> | --passphrase-env ENV] [--force]
 *   sign-manifest   --key <key.json> --input <draft.json> --out <manifest.json> [--artifacts-dir <dir>] [--sums-out <SHA256SUMS.txt>] [--passphrase <pw> | --passphrase-env ENV]
 *   verify-manifest --manifest <manifest.json> --pubkey <64-hex> [--backup-pubkey <64-hex>]
 */

import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const MANIFEST_DOMAIN_PREFIX = Buffer.from('HUMOCO-RELEASE-MANIFEST-V1\n', 'utf8');
const KEY_FORMAT_VERSION = 1;
const ED25519_PKCS8_PREFIX = Buffer.from('302e020100300506032b657004220420', 'hex');
const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

function assertNonEmptyPassphrase(passphrase) {
    if (typeof passphrase !== 'string' || passphrase.length < 8) {
        throw new Error('Passphrase must be at least 8 characters long.');
    }
}

export function generateEncryptedKeypair({ keyId, passphrase }) {
    if (typeof keyId !== 'string' || !keyId.trim()) {
        throw new Error('keyId must be a non-empty string (e.g. "release-v1").');
    }
    assertNonEmptyPassphrase(passphrase);

    const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
    const pkcs8Der = privateKey.export({ format: 'der', type: 'pkcs8' });
    const spkiDer = publicKey.export({ format: 'der', type: 'spki' });
    const publicKeyHex = spkiDer.subarray(-32).toString('hex');

    const salt = crypto.randomBytes(16);
    const iv = crypto.randomBytes(12);
    const kdfParams = { N: 32768, r: 8, p: 1, maxmem: 64 * 1024 * 1024 };
    const derivedKey = crypto.scryptSync(passphrase, salt, 32, kdfParams);
    const cipher = crypto.createCipheriv('aes-256-gcm', derivedKey, iv);
    const aad = Buffer.from(`humoco-release-key-v1:${keyId}`, 'utf8');
    cipher.setAAD(aad);
    const ciphertext = Buffer.concat([cipher.update(pkcs8Der), cipher.final()]);
    const authTag = cipher.getAuthTag();

    const encryptedKey = {
        format_version: KEY_FORMAT_VERSION,
        algorithm: 'ed25519',
        kdf: 'scrypt',
        kdf_params: { N: 32768, r: 8, p: 1 },
        key_id: keyId,
        public_key_hex: publicKeyHex,
        salt_b64: salt.toString('base64'),
        iv_b64: iv.toString('base64'),
        auth_tag_b64: authTag.toString('base64'),
        ciphertext_b64: ciphertext.toString('base64'),
    };

    return { encryptedKey, publicKeyHex };
}

export function decryptPrivateKey(encryptedKey, passphrase) {
    if (!encryptedKey || encryptedKey.format_version !== KEY_FORMAT_VERSION) {
        throw new Error('Unsupported encrypted release key format.');
    }
    if (typeof passphrase !== 'string' || passphrase.length === 0) {
        throw new Error('Missing passphrase to decrypt release key.');
    }
    const salt = Buffer.from(encryptedKey.salt_b64, 'base64');
    const iv = Buffer.from(encryptedKey.iv_b64, 'base64');
    const authTag = Buffer.from(encryptedKey.auth_tag_b64, 'base64');
    const ciphertext = Buffer.from(encryptedKey.ciphertext_b64, 'base64');
    const params = encryptedKey.kdf_params || { N: 32768, r: 8, p: 1 };
    const derivedKey = crypto.scryptSync(passphrase, salt, 32, {
        ...params,
        maxmem: 64 * 1024 * 1024,
    });

    const decipher = crypto.createDecipheriv('aes-256-gcm', derivedKey, iv);
    decipher.setAAD(Buffer.from(`humoco-release-key-v1:${encryptedKey.key_id}`, 'utf8'));
    decipher.setAuthTag(authTag);
    const pkcs8Der = Buffer.concat([decipher.update(ciphertext), decipher.final()]);
    return crypto.createPrivateKey({ key: pkcs8Der, format: 'der', type: 'pkcs8' });
}

export function sha256AndBytes(filePath) {
    const data = fs.readFileSync(filePath);
    const sha256 = crypto.createHash('sha256').update(data).digest('hex');
    return { sha256, bytes: data.length };
}

export function computeSha256Sums(artifactsDir) {
    const entries = fs.readdirSync(artifactsDir, { withFileTypes: true })
        .filter((d) => d.isFile() && d.name !== 'SHA256SUMS.txt' && d.name !== 'humoco-release-manifest.json')
        .map((d) => d.name)
        .sort();

    const byName = new Map();
    const lines = [];
    for (const filename of entries) {
        const meta = sha256AndBytes(path.join(artifactsDir, filename));
        byName.set(filename, meta);
        lines.push(`${meta.sha256}  ${filename}`);
    }
    return {
        byName,
        text: lines.length > 0 ? `${lines.join('\n')}\n` : '',
    };
}

function validateManifestPayload(payload) {
    if (!payload || payload.schema_version !== 1) {
        throw new Error('Manifest payload schema_version must equal 1.');
    }
    if (!Number.isInteger(payload.manifest_seq) || payload.manifest_seq < 1) {
        throw new Error('Manifest payload manifest_seq must be a positive integer.');
    }
    if (!payload.app || typeof payload.app.version !== 'string' || !payload.app.version.trim()) {
        throw new Error('Manifest payload app.version is required.');
    }
    if (!String(payload.app.release_url || '').startsWith('https://')) {
        throw new Error('Manifest payload app.release_url must start with https://.');
    }
    for (const [key, artifact] of Object.entries(payload.app.artifacts || {})) {
        if (!String(artifact.url || '').startsWith('https://')) {
            throw new Error(`Artifact ${key} url must start with https://.`);
        }
        if (!/^[0-9a-f]{64}$/.test(String(artifact.sha256 || ''))) {
            throw new Error(`Artifact ${key} sha256 must be 64 lowercase hex characters.`);
        }
        if (!Number.isInteger(artifact.bytes) || artifact.bytes <= 0) {
            throw new Error(`Artifact ${key} bytes must be a positive integer.`);
        }
    }
    if (!payload.sync || !String(payload.sync.latest_version || '').trim()) {
        throw new Error('Manifest payload sync.latest_version is required.');
    }
    if (payload.starter_sync_urls !== undefined) {
        if (!Array.isArray(payload.starter_sync_urls)) {
            throw new Error('Manifest payload starter_sync_urls must be an array.');
        }
        for (const rawUrl of payload.starter_sync_urls) {
            const url = typeof rawUrl === 'string' ? rawUrl.trim() : '';
            if (!url || !url.startsWith('https://') || /[\s\x00-\x1f\x7f]/.test(url)) {
                throw new Error(`Manifest payload starter_sync_urls entry is invalid: ${String(rawUrl)}`);
            }
        }
    }
}

export function signReleaseManifest({ payload, keyData, privateKey }) {
    validateManifestPayload(payload);
    const payloadBytes = Buffer.from(JSON.stringify(payload), 'utf8');
    const signedBytes = Buffer.concat([MANIFEST_DOMAIN_PREFIX, payloadBytes]);
    const sig = crypto.sign(null, signedBytes, privateKey).toString('hex');
    return {
        payload_b64: payloadBytes.toString('base64'),
        key_id: keyData.key_id,
        sig,
    };
}

export function verifyReleaseManifest({ envelope, activePubkeyHex, backupPubkeyHex }) {
    if (!envelope || typeof envelope !== 'object') {
        throw new Error('Invalid manifest envelope.');
    }
    const pubHex =
        envelope.key_id === 'release-v1'
            ? activePubkeyHex
            : envelope.key_id === 'backup-v1'
              ? backupPubkeyHex
              : null;
    if (!pubHex || !/^[0-9a-f]{64}$/i.test(pubHex)) {
        throw new Error(`No trusted verifying key configured for key_id '${envelope.key_id}'.`);
    }
    if (!/^[0-9a-f]{128}$/i.test(String(envelope.sig || ''))) {
        throw new Error('Manifest sig must be 128 hex characters.');
    }

    const payloadBytes = Buffer.from(String(envelope.payload_b64 || ''), 'base64');
    const signedBytes = Buffer.concat([MANIFEST_DOMAIN_PREFIX, payloadBytes]);
    const spkiDer = Buffer.concat([ED25519_SPKI_PREFIX, Buffer.from(pubHex, 'hex')]);
    const publicKey = crypto.createPublicKey({ key: spkiDer, format: 'der', type: 'spki' });
    const sigBuf = Buffer.from(envelope.sig, 'hex');

    const ok = crypto.verify(null, signedBytes, publicKey, sigBuf);
    if (!ok) {
        throw new Error('Ed25519 manifest signature verification failed.');
    }
    const payload = JSON.parse(payloadBytes.toString('utf8'));
    validateManifestPayload(payload);
    return payload;
}

export function seedBytesToEd25519PrivateKey(seed32) {
    const pkcs8 = Buffer.concat([ED25519_PKCS8_PREFIX, Buffer.from(seed32)]);
    return crypto.createPrivateKey({ key: pkcs8, format: 'der', type: 'pkcs8' });
}

function parseArgs(argv) {
    const args = {};
    const positionals = [];
    for (let i = 0; i < argv.length; i++) {
        const cur = argv[i];
        if (cur.startsWith('--')) {
            const key = cur.slice(2);
            const next = argv[i + 1];
            if (!next || next.startsWith('--')) {
                args[key] = true;
            } else {
                args[key] = next;
                i += 1;
            }
        } else {
            positionals.push(cur);
        }
    }
    return { cmd: positionals[0], args };
}

function resolvePassphrase(args) {
    if (typeof args.passphrase === 'string') {
        return args.passphrase;
    }
    if (typeof args['passphrase-env'] === 'string') {
        const val = process.env[args['passphrase-env']];
        if (!val) {
            throw new Error(`Environment variable ${args['passphrase-env']} is empty or unset.`);
        }
        return val;
    }
    throw new Error('Pass --passphrase <pw> or --passphrase-env <ENV_VAR>.');
}

function main() {
    const { cmd, args } = parseArgs(process.argv.slice(2));
    if (cmd === 'generate-key') {
        const outPath = args.out;
        const keyId = args['key-id'] || 'release-v1';
        if (!outPath) throw new Error('--out <key.json> is required.');
        if (fs.existsSync(outPath) && !args.force) {
            throw new Error(`Refusing to overwrite existing key file '${outPath}' without --force.`);
        }
        const passphrase = resolvePassphrase(args);
        const { encryptedKey, publicKeyHex } = generateEncryptedKeypair({ keyId, passphrase });
        fs.mkdirSync(path.dirname(path.resolve(outPath)), { recursive: true });
        fs.writeFileSync(outPath, `${JSON.stringify(encryptedKey, null, 2)}\n`, { mode: 0o600 });
        console.log(JSON.stringify({ key_id: keyId, public_key_hex: publicKeyHex, out: outPath }));
        return;
    }

    if (cmd === 'sign-manifest') {
        if (!args.key || !args.input || !args.out) {
            throw new Error('--key, --input, and --out are required.');
        }
        const passphrase = resolvePassphrase(args);
        const keyData = JSON.parse(fs.readFileSync(args.key, 'utf8'));
        const privateKey = decryptPrivateKey(keyData, passphrase);
        const payload = JSON.parse(fs.readFileSync(args.input, 'utf8'));

        if (args['artifacts-dir']) {
            const { byName, text } = computeSha256Sums(args['artifacts-dir']);
            for (const artifact of Object.values(payload.app?.artifacts || {})) {
                const match = byName.get(artifact.filename);
                if (match) {
                    artifact.sha256 = match.sha256;
                    artifact.bytes = match.bytes;
                }
            }
            if (payload.sync?.php_zip_url) {
                const zipName = path.basename(payload.sync.php_zip_url.split('?')[0]);
                const zipMatch = byName.get(zipName);
                if (zipMatch) {
                    payload.sync.php_zip_sha256 = zipMatch.sha256;
                }
            }
            if (args['sums-out']) {
                fs.writeFileSync(args['sums-out'], text, 'utf8');
            }
        }

        const envelope = signReleaseManifest({ payload, keyData, privateKey });
        fs.mkdirSync(path.dirname(path.resolve(args.out)), { recursive: true });
        fs.writeFileSync(args.out, `${JSON.stringify(envelope, null, 2)}\n`, 'utf8');
        console.log(`Signed manifest (${envelope.key_id}) written to ${args.out}`);
        return;
    }

    if (cmd === 'verify-manifest') {
        if (!args.manifest || !args.pubkey) {
            throw new Error('--manifest and --pubkey are required.');
        }
        const envelope = JSON.parse(fs.readFileSync(args.manifest, 'utf8'));
        const payload = verifyReleaseManifest({
            envelope,
            activePubkeyHex: args.pubkey,
            backupPubkeyHex: args['backup-pubkey'],
        });
        console.log(
            `Verified ${envelope.key_id} manifest_seq=${payload.manifest_seq} app=${payload.app.version} sync=${payload.sync.latest_version}`,
        );
        return;
    }

    throw new Error('Usage: release-manifest.mjs <generate-key|sign-manifest|verify-manifest> ...');
}

const isCliEntry = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isCliEntry) {
    try {
        main();
    } catch (err) {
        console.error(`ERROR: ${err.message}`);
        process.exit(1);
    }
}
