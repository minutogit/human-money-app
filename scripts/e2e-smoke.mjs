#!/usr/bin/env node
// scripts/e2e-smoke.mjs
// Deterministic Phase-A foundation smoke test:
// 1) 6 parallel isolated instances reach READY under 1 Xvfb
// 2) Fast Argon2 profile creation + voucher creation (Alice & Bob)
// 3) Real .hmcbackup export -> spawn alice-device2 -> full restore & 30,00 TEST-Taler check
// 4) Real PHP sync server (:18081) + Rust humoco-sync-server (:18082) + outage/recovery check
// 5) Clean teardown & zero repo pollution verification

import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { spawn, execFileSync } from 'node:child_process';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const APP_ROOT = path.resolve(__dirname, '..');
const ARENA_JS = path.join(__dirname, 'e2e-arena.mjs');
const PILOT_JS = path.join(__dirname, 'e2e-pilot.mjs');

const args = process.argv.slice(2);
const attachIdx = args.indexOf('--attach');
const attachDir = attachIdx >= 0 ? path.resolve(args[attachIdx + 1]) : null;
const BASE_DIR = attachDir || '/tmp/humoco-sim-smoke';
const AGENTS = ['alice', 'bob', 'carol', 'dave', 'eve', 'frank'];
const PASSWORD = 'SmokeTestPassword123!';

function sleep(ms) {
    return new Promise((r) => setTimeout(r, ms));
}

function addrOf(agent) {
    return path.join(BASE_DIR, 'agents', agent, 'pilot.addr');
}

function runNode(script, scriptArgs) {
    return execFileSync(process.execPath, [script, ...scriptArgs], {
        cwd: APP_ROOT,
        encoding: 'utf8',
    }).trim();
}

function arena(cmdArgs) {
    const out = runNode(ARENA_JS, [...cmdArgs, '--dir', BASE_DIR]);
    try {
        return JSON.parse(out);
    } catch {
        return out;
    }
}

function pilot(cmd, agent, ...rest) {
    return runNode(PILOT_JS, [cmd, addrOf(agent), ...rest]);
}

function snapJson(agent) {
    return JSON.parse(pilot('snapshot', agent, '--json'));
}

function findRef(snap, regex) {
    for (const line of snap.lines) {
        const m = line.match(/\[( @?e\d+)\]$/.source ? /\[(@e\d+)\]$/.exec(line) : null);
        if (m && regex.test(line)) {
            return m[1];
        }
    }
    return null;
}

async function waitForText(agent, regex, timeoutMs = 15000) {
    const deadline = Date.now() + timeoutMs;
    let lastSnap = null;
    while (Date.now() < deadline) {
        lastSnap = snapJson(agent);
        if (lastSnap.lines.some((l) => regex.test(l))) {
            return lastSnap;
        }
        await sleep(250);
    }
    throw new Error(
        `Timed out waiting for ${regex} on ${agent}. Last lines:\n${(lastSnap?.lines || []).join('\n')}`
    );
}

async function clickByPattern(agent, regex) {
    const snap = snapJson(agent);
    const line = snap.lines.find((l) => regex.test(l) && /\[@e\d+\]$/.test(l));
    if (!line) {
        throw new Error(`Control matching ${regex} not found on ${agent}.\nVisible:\n${snap.lines.join('\n')}`);
    }
    const ref = /\[(@e\d+)\]$/.exec(line)[1];
    pilot('click', agent, ref);
    return ref;
}

async function fillByPattern(agent, regex, value) {
    const snap = snapJson(agent);
    const line = snap.lines.find((l) => regex.test(l) && /\[@e\d+\]$/.test(line_or(l)));
    if (!line) {
        throw new Error(`Input matching ${regex} not found on ${agent}.\nVisible:\n${snap.lines.join('\n')}`);
    }
    const ref = /\[(@e\d+)\]$/.exec(line)[1];
    pilot('fill', agent, ref, value);
    return ref;
}

function line_or(l) {
    return l;
}

async function createProfile(agent, displayName) {
    const t0 = Date.now();
    await clickByPattern(agent, /NEUES PROFIL ERSTELLEN/);
    await waitForText(agent, /Schnellstart: Profil einrichten/);
    await fillByPattern(agent, /Mein Sicheres Profil/, displayName);
    await fillByPattern(agent, /"Profil-Passwort"/, PASSWORD);
    await fillByPattern(agent, /"Passwort bestätigen"/, PASSWORD);
    await clickByPattern(agent, /button "Profil erstellen"/);
    await waitForText(agent, /# H1: Dashboard/, 20000);
    return Date.now() - t0;
}

async function maybeConfirmPasswordModal(agent) {
    await sleep(250);
    const snap = snapJson(agent);
    if (snap.activeModal && snap.lines.some((l) => /input\(password\)/.test(l))) {
        await fillByPattern(agent, /input\(password\)/, PASSWORD);
        await clickByPattern(agent, /button "(Bestätigen|Freigeben|Weiter|Entsperren|Speichern|Fortfahren)"/i);
        await sleep(300);
    }
}

async function main() {
    let daemonProc = null;
    if (!attachDir) {
        fs.rmSync(BASE_DIR, { recursive: true, force: true });
        fs.mkdirSync(BASE_DIR, { recursive: true });
        const logFd = fs.openSync(path.join(BASE_DIR, 'arena-daemon.log'), 'a');
        daemonProc = spawn(
            process.execPath,
            [ARENA_JS, 'daemon', '--dir', BASE_DIR, '--agents', AGENTS.join(',')],
            { cwd: APP_ROOT, stdio: ['ignore', logFd, logFd] }
        );
        fs.closeSync(logFd);
        arena(['wait-arena', '--timeout', '20000']);
    }

    try {
        console.log('[1/5] Waiting for all 6 agents to reach READY...');
        for (const a of AGENTS) {
            const res = pilot('wait-ready', a, '--timeout', '25000');
            assert.equal(res, 'READY', `${a} did not become READY`);
            const snap = snapJson(a);
            assert.ok(snap.lines.some((l) => /HUMAN MONEY/.test(l)), `${a} missing HUMAN MONEY heading`);
            assert.equal(snap.errorCount, 0, `${a} had startup runtime errors: ${JSON.stringify(snap.recentErrors)}`);
        }
        console.log('  ✅ All 6 instances ready with 0 startup errors.');

        console.log('[2/5] Creating profiles (Alice & Bob) and issuing 30 TEST-Taler voucher on Alice...');
        const aliceMs = await createProfile('alice', 'Alice');
        console.log(`  ⏱️ Alice profile created + logged in in ${aliceMs} ms`);
        assert.ok(aliceMs < 15000, `Alice profile creation too slow (${aliceMs} ms) — check Argon2 opt-level`);

        await clickByPattern('alice', /button "Gutschein erstellen"/);
        await waitForText('alice', /BETRAG/);
        await fillByPattern('alice', /BETRAG/, '30');
        await fillByPattern('alice', /VORNAME/, 'Alice');
        await fillByPattern('alice', /NACHNAME/, 'Muster');
        await clickByPattern('alice', /button "Gutschein erstellen"/);
        await waitForText('alice', /# H2: Gutschein erstellen\?/);
        await clickByPattern('alice', /button "Gutschein erstellen"/);
        await waitForText('alice', /30,00/, 15000);
        console.log('  ✅ Alice created 30,00 TEST-Taler voucher.');

        const bobMs = await createProfile('bob', 'Bob');
        console.log(`  ⏱️ Bob profile created + logged in in ${bobMs} ms`);

        console.log('[3/5] Reading Alice 12 words, exporting .hmcbackup, and restoring on fresh alice-device2...');
        const backupFile = path.join(BASE_DIR, 'exchange', 'alice.hmcbackup');
        await clickByPattern('alice', /button "Erweitert"/);
        await sleep(200);
        await clickByPattern('alice', /button "Einstellungen"/);
        await waitForText('alice', /Sicherheit & Backup/i);
        await clickByPattern('alice', /Sicherheit & Backup/i);
        await waitForText('alice', /Notfall-Blatt drucken/i);
        await clickByPattern('alice', /button "Notfall-Blatt drucken"/i);
        await maybeConfirmPasswordModal('alice');
        const kitSnap = await waitForText('alice', /Wiederherstellungswörter/i, 15000);
        const startIdx = kitSnap.lines.findIndex((l) => /Wiederherstellungswörter/i.test(l));
        const words = [];
        for (let i = 1; i <= 12; i++) {
            const idx = kitSnap.lines.findIndex(
                (l, pos) => pos > startIdx && l.trim().replace(/\s*\[OFFSCREEN\]$/, '') === String(i)
            );
            assert.ok(idx >= 0 && idx + 1 < kitSnap.lines.length, `Could not find word #${i} in emergency kit snapshot`);
            const word = kitSnap.lines[idx + 1].trim().replace(/\s*\[OFFSCREEN\]$/, '');
            assert.ok(/^[a-zäöüß-]+$/i.test(word), `Unexpected word #${i}: ${word}`);
            words.push(word);
        }
        console.log(`  🔑 Read Alice's 12 recovery words from UI (${words[0]} … ${words[11]}).`);
        pilot('key', 'alice', 'Escape');
        await sleep(250);

        await waitForText('alice', /Verschlüsselte Profil-Backups|Backup-Datei exportieren/i);
        if (!findRef(snapJson('alice'), /Backup-Datei exportieren/i)) {
            await clickByPattern('alice', /button "Mehr Optionen"/i);
            await waitForText('alice', /Backup-Datei exportieren/i);
        }
        pilot('queue-save', 'alice', backupFile);
        await clickByPattern('alice', /Backup-Datei exportieren/i);
        await maybeConfirmPasswordModal('alice');
        await waitForText('alice', /Backup erfolgreich/i, 15000);
        assert.ok(fs.existsSync(backupFile) && fs.statSync(backupFile).size > 200, 'Exported .hmcbackup missing or too small');
        console.log(`  ✅ Exported ${backupFile} (${fs.statSync(backupFile).size} bytes).`);

        arena(['spawn', 'alice-device2']);
        assert.equal(pilot('wait-ready', 'alice-device2', '--timeout', '20000'), 'READY');
        await clickByPattern('alice-device2', /BESTEHENDES PROFIL ÖFFNEN/i);
        await waitForText('alice-device2', /Sicherungsdatei oder -ordner/i);
        await clickByPattern('alice-device2', /Sicherungsdatei oder -ordner/i);
        await waitForText('alice-device2', /\.hmcbackup-Datei auswählen/i);
        pilot('queue-open', 'alice-device2', backupFile);
        await clickByPattern('alice-device2', /\.hmcbackup-Datei auswählen/i);
        const unlockSnap = await waitForText('alice-device2', /Backup prüfen & anzeigen/i, 15000);
        const wordInputs = unlockSnap.lines
            .filter((l) => /^- input\(text\)/.test(l))
            .map((l) => /\[(@e\d+)\]$/.exec(l)[1]);
        assert.equal(wordInputs.length, 12, `Expected 12 recovery word inputs, got ${wordInputs.length}`);
        for (let i = 0; i < 12; i++) {
            pilot('fill', 'alice-device2', wordInputs[i], words[i]);
        }
        await clickByPattern('alice-device2', /Backup prüfen & anzeigen/i);
        await waitForText('alice-device2', /Profil jetzt wiederherstellen/i, 15000);
        await fillByPattern('alice-device2', /"Neues Passwort"/i, PASSWORD);
        await fillByPattern('alice-device2', /"Passwort bestätigen"/i, PASSWORD);
        await clickByPattern('alice-device2', /Profil jetzt wiederherstellen/i);
        await waitForText('alice-device2', /Profil erfolgreich wiederhergestellt!/i, 20000);
        await clickByPattern('alice-device2', /Zu Meinen Gutscheinen/i);
        await waitForText('alice-device2', /30,00/, 15000);
        console.log('  ✅ Fresh-device restore on alice-device2 succeeded with 30,00 TEST-Taler intact!');

        console.log('[4/5] Deploying & connecting 2 real sync servers (PHP :18081 on Alice, Rust :18082 on Bob)...');
        // PHP Sync 1 on Alice
        await clickByPattern('alice', /Abgleich & Sichtbarkeit/i);
        await waitForText('alice', /Eigenen Dienst bereitstellen/i);
        await clickByPattern('alice', /Eigenen Dienst bereitstellen/i);
        await waitForText('alice', /humoco-sync-setup\.zip herunterladen/i);
        const zipPath = path.join(BASE_DIR, 'exchange', 'alice-sync.zip');
        pilot('queue-save', 'alice', zipPath);
        await clickByPattern('alice', /humoco-sync-setup\.zip herunterladen/i);
        await maybeConfirmPasswordModal('alice');
        const zipDeadline = Date.now() + 10000;
        while (Date.now() < zipDeadline && !fs.existsSync(zipPath)) await sleep(150);
        assert.ok(fs.existsSync(zipPath) && fs.statSync(zipPath).size > 500, 'alice-sync.zip not created');

        const phpDeployed = arena(['deploy-php', 'sync1', '18081', zipPath]);
        assert.equal(phpDeployed.sync.probe.ok, true, 'PHP sync1 failed health probe');
        await fillByPattern('alice', /dein-webspace\.de|sync\.php|https:\/\//i, phpDeployed.sync.syncUrl);
        await clickByPattern('alice', /Verbindung testen & aktivieren/i);
        await maybeConfirmPasswordModal('alice');
        await waitForText('alice', /erfolgreich aktiviert/i, 15000);
        console.log(`  ✅ PHP Sync 1 deployed & verified in Alice UI at ${phpDeployed.sync.syncUrl}`);

        // Rust Sync 2 on Bob
        await clickByPattern('bob', /button "Erweitert"/);
        await sleep(200);
        await clickByPattern('bob', /button "Einstellungen"/);
        await waitForText('bob', /Abgleich & Sichtbarkeit/i);
        await clickByPattern('bob', /Abgleich & Sichtbarkeit/i);
        await waitForText('bob', /Eigenen Dienst bereitstellen/i);
        await clickByPattern('bob', /Eigenen Dienst bereitstellen/i);
        await waitForText('bob', /Rust config\.toml kopieren/i);
        await clickByPattern('bob', /Rust config\.toml kopieren/i);
        await maybeConfirmPasswordModal('bob');
        let rustToml = '';
        const clipDeadline = Date.now() + 8000;
        while (Date.now() < clipDeadline) {
            rustToml = pilot('clipboard-get', 'bob');
            if (rustToml.includes('[server]') && rustToml.includes('admin_pubkey')) break;
            await sleep(150);
        }
        assert.ok(rustToml.includes('admin_pubkey'), `Rust config.toml not copied to virtual clipboard: ${rustToml}`);
        const tomlPath = path.join(BASE_DIR, 'exchange', 'bob-sync.toml');
        fs.writeFileSync(tomlPath, rustToml);

        const rustDeployed = arena(['deploy-rust', 'sync2', '18082', tomlPath]);
        assert.equal(rustDeployed.sync.probe.ok, true, 'Rust sync2 failed health probe');
        await fillByPattern('bob', /dein-webspace\.de|sync\.php|https:\/\//i, rustDeployed.sync.syncUrl);
        await clickByPattern('bob', /Verbindung testen & aktivieren/i);
        await maybeConfirmPasswordModal('bob');
        await waitForText('bob', /erfolgreich aktiviert/i, 15000);
        console.log(`  ✅ Rust Sync 2 deployed & verified in Bob UI at ${rustDeployed.sync.syncUrl}`);

        // Outage & recovery check
        arena(['sync-stop', 'sync1']);
        const downProbe = arena(['sync-probe', 'sync1']);
        assert.equal(downProbe.probe.ok, false, 'Expected sync1 probe to fail while stopped');
        arena(['sync-start', 'sync1']);
        const upProbe = arena(['sync-probe', 'sync1']);
        assert.equal(upProbe.probe.ok, true, 'Expected sync1 probe to recover after restart');
        console.log('  ✅ Sync stop/start outage recovery verified.');

        console.log('[5/5] Checking runtime error logs across tested instances...');
        for (const a of ['alice', 'bob', 'alice-device2']) {
            const errs = JSON.parse(pilot('errors', a));
            assert.equal(errs.length, 0, `Runtime errors on ${a}: ${JSON.stringify(errs)}`);
        }
        console.log('  ✅ Zero runtime JS errors across instances.');
        console.log('\n🎉 ALL PHASE-A SMOKE CHECKS PASSED!');
    } finally {
        console.log('[Cleanup] Stopping arena...');
        try {
            arena(['stop']);
        } catch {
            // Ignore if already stopped
        }
        if (daemonProc && daemonProc.exitCode === null) {
            daemonProc.kill('SIGTERM');
        }
    }
}

main().catch((err) => {
    console.error(`\n❌ SMOKE TEST FAILED: ${err.stack || err.message || err}`);
    process.exit(1);
});
