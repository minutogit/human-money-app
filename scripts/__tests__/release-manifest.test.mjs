import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import {
    computeSha256Sums,
    decryptPrivateKey,
    generateEncryptedKeypair,
    seedBytesToEd25519PrivateKey,
    signReleaseManifest,
    verifyReleaseManifest,
} from '../release-manifest.mjs';

const CLI_PATH = path.resolve(import.meta.dirname, '../release-manifest.mjs');

function makeTempDir() {
    return fs.mkdtempSync(path.join(os.tmpdir(), 'humoco-release-cli-'));
}

function makeSamplePayload(filename = 'Human-Money-App_1.0.0_amd64.AppImage') {
    return {
        schema_version: 1,
        manifest_seq: 42,
        published_at: '2026-12-01T12:00:00Z',
        app: {
            version: '1.0.0',
            security: false,
            min_safe_version: null,
            requires_backup_notice: false,
            notes_i18n: { en: 'Initial v1.0.0 release', de: 'Erstes v1.0.0 Release' },
            release_url: 'https://github.com/minutogit/human-money-app/releases/tag/v1.0.0',
            artifacts: {
                'linux-x86_64-appimage': {
                    url: `https://github.com/minutogit/human-money-app/releases/download/v1.0.0/${filename}`,
                    sha256: '00'.repeat(32),
                    bytes: 1,
                    filename,
                },
            },
        },
        sync: {
            latest_version: '0.1.6',
            min_protocol_version: 1,
            security: false,
            php_zip_url: 'https://github.com/minutogit/humoco-sync/releases/download/v0.1.6/humoco-sync-php-0.1.6.zip',
            php_zip_sha256: 'aa'.repeat(32),
            release_url: 'https://github.com/minutogit/humoco-sync/releases/tag/v0.1.6',
        },
    };
}

// 1. Keypair encryption + decryption + CLI roundtrip + SHA256SUMS computation
{
    const dir = makeTempDir();
    try {
        const keyPath = path.join(dir, 'release-v1.key.json');
        const artifactsDir = path.join(dir, 'artifacts');
        fs.mkdirSync(artifactsDir);
        const appImageBytes = Buffer.from('fake-appimage-binary-content');
        fs.writeFileSync(path.join(artifactsDir, 'Human-Money-App_1.0.0_amd64.AppImage'), appImageBytes);
        fs.writeFileSync(path.join(artifactsDir, 'humoco-sync-php-0.1.6.zip'), Buffer.from('zip-bytes'));

        const env = { ...process.env, TEST_REL_PW: 'correct-horse-battery-staple' };
        const genOut = JSON.parse(
            execFileSync(
                process.execPath,
                [CLI_PATH, 'generate-key', '--out', keyPath, '--key-id', 'release-v1', '--passphrase-env', 'TEST_REL_PW'],
                { env, encoding: 'utf8' },
            ),
        );
        assert.equal(genOut.key_id, 'release-v1');
        assert.match(genOut.public_key_hex, /^[0-9a-f]{64}$/);

        const draftPath = path.join(dir, 'draft.json');
        const manifestPath = path.join(dir, 'humoco-release-manifest.json');
        const sumsPath = path.join(artifactsDir, 'SHA256SUMS.txt');
        fs.writeFileSync(draftPath, JSON.stringify(makeSamplePayload()), 'utf8');

        execFileSync(
            process.execPath,
            [
                CLI_PATH,
                'sign-manifest',
                '--key', keyPath,
                '--input', draftPath,
                '--out', manifestPath,
                '--artifacts-dir', artifactsDir,
                '--sums-out', sumsPath,
                '--passphrase-env', 'TEST_REL_PW',
            ],
            { env, encoding: 'utf8' },
        );

        const verifyOut = execFileSync(
            process.execPath,
            [CLI_PATH, 'verify-manifest', '--manifest', manifestPath, '--pubkey', genOut.public_key_hex],
            { encoding: 'utf8' },
        );
        assert.match(verifyOut, /Verified release-v1 manifest_seq=42 app=1\.0\.0 sync=0\.1\.6/);

        const envelope = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
        const decoded = verifyReleaseManifest({
            envelope,
            activePubkeyHex: genOut.public_key_hex,
        });
        const expectedAppSha = crypto.createHash('sha256').update(appImageBytes).digest('hex');
        assert.equal(decoded.app.artifacts['linux-x86_64-appimage'].sha256, expectedAppSha);
        assert.equal(decoded.app.artifacts['linux-x86_64-appimage'].bytes, appImageBytes.length);
        assert.equal(
            decoded.sync.php_zip_sha256,
            crypto.createHash('sha256').update(Buffer.from('zip-bytes')).digest('hex'),
        );
        assert.match(fs.readFileSync(sumsPath, 'utf8'), new RegExp(`${expectedAppSha}  Human-Money-App_1\\.0\\.0_amd64\\.AppImage`));
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }
}

// 2. Wrong passphrase, tampered manifest, and backup-v1 key rotation
{
    const { encryptedKey, publicKeyHex } = generateEncryptedKeypair({
        keyId: 'backup-v1',
        passphrase: 'strong-passphrase-1',
    });
    assert.throws(() => decryptPrivateKey(encryptedKey, 'wrong-passphrase-2'));

    const privateKey = decryptPrivateKey(encryptedKey, 'strong-passphrase-1');
    const envelope = signReleaseManifest({
        payload: makeSamplePayload(),
        keyData: encryptedKey,
        privateKey,
    });
    const verified = verifyReleaseManifest({
        envelope,
        activePubkeyHex: 'ff'.repeat(32),
        backupPubkeyHex: publicKeyHex,
    });
    assert.equal(verified.manifest_seq, 42);

    // Tamper 1 bit of payload_b64 -> verify MUST throw
    const tampered = {
        ...envelope,
        payload_b64: Buffer.from(
            JSON.stringify({ ...makeSamplePayload(), manifest_seq: 43 }),
            'utf8',
        ).toString('base64'),
    };
    assert.throws(
        () => verifyReleaseManifest({ envelope: tampered, activePubkeyHex: 'ff'.repeat(32), backupPubkeyHex: publicKeyHex }),
        /signature verification failed/,
    );
}

// 3. Cross-check placeholder seed byte 0x51 matches Rust PLACEHOLDER_ACTIVE_RELEASE_PUBKEY_HEX
{
    const priv = seedBytesToEd25519PrivateKey(Buffer.alloc(32, 0x51));
    const envelope = signReleaseManifest({
        payload: makeSamplePayload(),
        keyData: { key_id: 'release-v1' },
        privateKey: priv,
    });
    const verified = verifyReleaseManifest({
        envelope,
        activePubkeyHex: 'c050c5637a44fa8629fff3cccce2300cb362a63d99d95fc54145266f4332445a',
    });
    assert.equal(verified.app.version, '1.0.0');
}

// 4. computeSha256Sums ignores manifest/sums files
{
    const dir = makeTempDir();
    try {
        fs.writeFileSync(path.join(dir, 'SHA256SUMS.txt'), 'old', 'utf8');
        fs.writeFileSync(path.join(dir, 'humoco-release-manifest.json'), '{}', 'utf8');
        fs.writeFileSync(path.join(dir, 'installer.exe'), Buffer.from('exe'), 'utf8');
        const { byName } = computeSha256Sums(dir);
        assert.deepEqual([...byName.keys()], ['installer.exe']);
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }
}

console.log('All release-manifest CLI tests passed.');
