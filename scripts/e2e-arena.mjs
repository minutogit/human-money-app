#!/usr/bin/env node
// scripts/e2e-arena.mjs
// Reusable multi-instance E2E Arena Manager for human-money-app + local PHP/Rust humoco-sync servers.
// Owns 1 shared Xvfb display (unless --headed), N isolated app processes, and M local sync servers
// inside the same process tree / network namespace, controlled via <dir>/arena.sock.

import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { spawn, execFileSync } from 'node:child_process';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const APP_ROOT = path.resolve(__dirname, '..');
const ECOSYSTEM_ROOT = path.resolve(APP_ROOT, '..');
const APP_BIN = path.join(APP_ROOT, 'src-tauri/target/debug/human_money_app');
const PHP_SYNC_SRC = path.join(ECOSYSTEM_ROOT, 'humoco-sync/php');
const RUST_SYNC_BIN = path.join(ECOSYSTEM_ROOT, 'humoco-sync/rust/target/debug/humoco-sync-server');
const DEFAULT_DIR = '/tmp/humoco-sim';

function parseArgs(argv) {
    const positionals = [];
    const flags = {};
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (!arg.startsWith('--')) {
            positionals.push(arg);
            continue;
        }
        const eq = arg.indexOf('=');
        if (eq >= 0) {
            flags[arg.slice(2, eq)] = arg.slice(eq + 1);
        } else {
            const key = arg.slice(2);
            const next = argv[i + 1];
            if (next !== undefined && !next.startsWith('--') && ['dir', 'agents', 'timeout', 'syncs'].includes(key)) {
                flags[key] = next;
                i++;
            } else {
                flags[key] = true;
            }
        }
    }
    return { positionals, flags };
}

function usage() {
    console.error(`Usage:
  node scripts/e2e-arena.mjs daemon [--dir /tmp/humoco-sim] [--agents alice,bob,...] [--headed]
  node scripts/e2e-arena.mjs start [--dir /tmp/humoco-sim] [--agents alice,bob,...] [--headed]
  node scripts/e2e-arena.mjs wait-arena [--dir /tmp/humoco-sim] [--timeout 15000]
  node scripts/e2e-arena.mjs status [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs spawn <agent> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs kill <agent> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs deploy-php <syncName> <port> [setupZipPath] [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs deploy-rust <syncName> <port> <configTomlPath> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs sync-stop <syncName> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs sync-start <syncName> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs sync-probe <syncName> [--dir /tmp/humoco-sim]
  node scripts/e2e-arena.mjs stop [--dir /tmp/humoco-sim]`);
    process.exit(2);
}

function sleep(ms) {
    return new Promise((r) => setTimeout(r, ms));
}

function validateName(name, label = 'name') {
    if (!name || !/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,40}$/.test(name)) {
        throw new Error(`Invalid ${label}: ${JSON.stringify(name)}`);
    }
    return name;
}

function arenaRequest(baseDir, method, route, body = null) {
    const sockPath = path.join(baseDir, 'arena.sock');
    if (!fs.existsSync(sockPath)) {
        throw new Error(`Arena socket not found at ${sockPath}. Is the arena running?`);
    }
    const tokenPath = path.join(baseDir, 'arena.token');
    const token = fs.existsSync(tokenPath) ? fs.readFileSync(tokenPath, 'utf8').trim() : '';
    const headers = { 'X-Arena-Token': token };
    let payload = null;
    if (body !== null) {
        payload = Buffer.from(JSON.stringify(body), 'utf8');
        headers['Content-Type'] = 'application/json';
        headers['Content-Length'] = String(payload.length);
    }
    return new Promise((resolve, reject) => {
        const req = http.request({ socketPath: sockPath, path: route, method, headers }, (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => {
                const raw = Buffer.concat(chunks).toString('utf8');
                let parsed;
                try {
                    parsed = JSON.parse(raw);
                } catch {
                    reject(new Error(`HTTP ${res.statusCode}: ${raw}`));
                    return;
                }
                if (res.statusCode < 200 || res.statusCode >= 300 || parsed.ok === false) {
                    reject(new Error(parsed.error || `HTTP ${res.statusCode}`));
                    return;
                }
                resolve(parsed);
            });
        });
        req.on('error', reject);
        if (payload) req.write(payload);
        req.end();
    });
}

function patchRustConfigToml(rawToml, port) {
    const replacements = {
        bind: `"127.0.0.1:${port}"`,
        public_base_url: `"http://127.0.0.1:${port}"`,
        db_path: '"./data/humoco-sync.redb"',
        trusted_proxy_hops: '0',
        ip_requests_per_minute: '10000',
        pubkey_requests_per_minute: '5000',
        max_registrations_per_ipv4_24_per_day: '1000',
    };
    const seen = new Set();
    const lines = rawToml.split(/\r?\n/).map((line) => {
        const m = line.match(/^\s*([a-z0-9_]+)\s*=/);
        if (m && Object.prototype.hasOwnProperty.call(replacements, m[1])) {
            seen.add(m[1]);
            return `${m[1]} = ${replacements[m[1]]}`;
        }
        return line;
    });
    // Ensure server/security overrides exist even if omitted in input template
    if (!seen.has('bind') || !seen.has('public_base_url')) {
        throw new Error('config.toml missing [server] bind/public_base_url fields');
    }
    return lines.join('\n');
}

function findFreeXDisplay() {
    for (let d = 90; d <= 199; d++) {
        if (!fs.existsSync(`/tmp/.X11-unix/X${d}`) && !fs.existsSync(`/tmp/.X${d}-lock`)) {
            return `:${d}`;
        }
    }
    throw new Error('No free X11 display number found in :90..:199');
}

async function probeLocalUrl(url, timeoutMs = 1500) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
        const res = await fetch(url, { signal: controller.signal });
        const text = await res.text();
        return { ok: res.ok, status: res.status, body: text.slice(0, 600) };
    } catch (err) {
        return { ok: false, status: 0, error: err.message || String(err) };
    } finally {
        clearTimeout(timer);
    }
}

async function runDaemon(baseDir, initialAgents, headed) {
    if (!fs.existsSync(APP_BIN)) {
        throw new Error(`E2E binary missing at ${APP_BIN}. Build with: cargo build --offline --features e2e-pilot,tauri/custom-protocol --bin human_money_app`);
    }

    fs.mkdirSync(baseDir, { recursive: true });
    const exchangeDir = path.join(baseDir, 'exchange');
    const agentsRoot = path.join(baseDir, 'agents');
    const syncsRoot = path.join(baseDir, 'syncs');
    fs.mkdirSync(exchangeDir, { recursive: true });
    fs.mkdirSync(agentsRoot, { recursive: true });
    fs.mkdirSync(syncsRoot, { recursive: true });

    const sockPath = path.join(baseDir, 'arena.sock');
    const tokenPath = path.join(baseDir, 'arena.token');
    const pidsPath = path.join(baseDir, 'arena.pids');
    if (fs.existsSync(sockPath)) fs.rmSync(sockPath, { force: true });

    const token = crypto.randomBytes(16).toString('hex');
    fs.writeFileSync(tokenPath, `${token}\n`, { mode: 0o600 });

    let display = process.env.DISPLAY || '';
    let xauthority = '';
    let xvfbProc = null;

    if (!headed) {
        display = findFreeXDisplay();
        const xvfbLog = fs.openSync(path.join(baseDir, 'xvfb.log'), 'a');
        xvfbProc = spawn('Xvfb', [display, '-screen', '0', '1280x900x24', '-nolisten', 'tcp', '-ac'], {
            stdio: ['ignore', xvfbLog, xvfbLog],
        });
        fs.closeSync(xvfbLog);
        const dispNum = display.slice(1);
        const lockPath = `/tmp/.X${dispNum}-lock`;
        const deadline = Date.now() + 8000;
        while (Date.now() < deadline) {
            if (xvfbProc.exitCode !== null) {
                throw new Error(`Xvfb exited early with code ${xvfbProc.exitCode}`);
            }
            if (fs.existsSync(lockPath) || fs.existsSync(`/tmp/.X11-unix/X${dispNum}`)) break;
            await sleep(100);
        }
        if (!fs.existsSync(lockPath) && !fs.existsSync(`/tmp/.X11-unix/X${dispNum}`)) {
            throw new Error(`Timed out waiting for Xvfb display ${display}`);
        }
        await sleep(250);
    } else {
        if (!display) display = ':0';
        const uid = process.getuid?.() ?? 1000;
        const candidates = [
            process.env.XAUTHORITY,
            path.join(process.env.HOME || os.homedir(), '.Xauthority'),
            `/run/user/${uid}/gdm/Xauthority`,
        ].filter(Boolean);
        xauthority = candidates.find((p) => fs.existsSync(p)) || '';
    }

    const agents = new Map();
    const syncs = new Map();
    let shuttingDown = false;

    function writePidLedger() {
        const lines = [`daemon=${process.pid}`];
        if (xvfbProc?.pid) lines.push(`xvfb=${xvfbProc.pid}`);
        for (const [name, info] of agents.entries()) {
            if (info.proc?.pid) lines.push(`agent:${name}=${info.proc.pid}`);
        }
        for (const [name, info] of syncs.entries()) {
            if (info.proc?.pid) lines.push(`sync:${name}=${info.proc.pid}`);
        }
        fs.writeFileSync(pidsPath, `${lines.join('\n')}\n`);
    }

    function terminateProc(proc, timeoutMs = 2000) {
        return new Promise((resolve) => {
            if (!proc || proc.exitCode !== null || proc.killed) {
                resolve();
                return;
            }
            let done = false;
            const finish = () => {
                if (done) return;
                done = true;
                resolve();
            };
            proc.once('exit', finish);
            try {
                proc.kill('SIGTERM');
            } catch {
                finish();
                return;
            }
            setTimeout(() => {
                if (!done && proc.exitCode === null) {
                    try {
                        proc.kill('SIGKILL');
                    } catch {
                        // Ignore
                    }
                }
                finish();
            }, timeoutMs);
        });
    }

    function spawnAgent(rawName) {
        const name = validateName(rawName, 'agent');
        if (agents.has(name) && agents.get(name).proc?.exitCode === null) {
            throw new Error(`Agent '${name}' is already running`);
        }
        const agentDir = path.join(agentsRoot, name);
        for (const sub of ['home', 'xdg-data', 'xdg-config', 'xdg-cache', 'data']) {
            fs.mkdirSync(path.join(agentDir, sub), { recursive: true });
        }
        const addrFile = path.join(agentDir, 'pilot.addr');
        const pilotSock = path.join(agentDir, 'pilot.sock');
        fs.rmSync(addrFile, { force: true });
        fs.rmSync(pilotSock, { force: true });

        const logPath = path.join(agentDir, 'app.log');
        const logFd = fs.openSync(logPath, 'a');
        const env = {
            ...process.env,
            DISPLAY: display,
            HOME: path.join(agentDir, 'home'),
            XDG_DATA_HOME: path.join(agentDir, 'xdg-data'),
            XDG_CONFIG_HOME: path.join(agentDir, 'xdg-config'),
            XDG_CACHE_HOME: path.join(agentDir, 'xdg-cache'),
            HUMOCO_DATA_DIR: path.join(agentDir, 'data'),
            HUMOCO_PILOT_ADDR_FILE: addrFile,
            HUMOCO_E2E_EXCHANGE_DIR: exchangeDir,
            HUMOCO_E2E_INSTANCE_ID: `e2e-device-${name}`,
            HUMOCO_ALLOW_LOOPBACK_SYNC: '1',
        };
        if (!headed) {
            env.WEBKIT_DISABLE_COMPOSITING_MODE = '1';
            env.WEBKIT_DISABLE_DMABUF_RENDERER = '1';
            env.LIBGL_ALWAYS_SOFTWARE = '1';
        } else if (xauthority) {
            env.XAUTHORITY = xauthority;
        }
        const proc = spawn(APP_BIN, ['--allow-multiple'], {
            env,
            stdio: ['ignore', logFd, logFd],
        });
        fs.closeSync(logFd);

        const info = {
            name,
            dir: agentDir,
            addrFile,
            logPath,
            proc,
            startedAt: new Date().toISOString(),
        };
        agents.set(name, info);
        proc.on('exit', () => {
            writePidLedger();
        });
        writePidLedger();
        return {
            name,
            pid: proc.pid,
            addrFile,
            logPath,
        };
    }

    async function killAgent(rawName) {
        const name = validateName(rawName, 'agent');
        const info = agents.get(name);
        if (!info) {
            throw new Error(`Unknown agent '${name}'`);
        }
        await terminateProc(info.proc);
        fs.rmSync(info.addrFile, { force: true });
        fs.rmSync(path.join(info.dir, 'pilot.sock'), { force: true });
        agents.delete(name);
        writePidLedger();
        return { killed: name };
    }

    async function startSyncProc(info) {
        if (info.proc && info.proc.exitCode === null) {
            await terminateProc(info.proc);
        }
        const logFd = fs.openSync(info.logPath, 'a');
        let proc;
        if (info.kind === 'php') {
            proc = spawn('php', ['-S', `127.0.0.1:${info.port}`, '-t', info.dir, path.join(info.dir, 'sync.php')], {
                cwd: info.dir,
                env: { ...process.env, HUMOCO_DISABLE_RATE_LIMIT: '1' },
                stdio: ['ignore', logFd, logFd],
            });
        } else {
            proc = spawn(RUST_SYNC_BIN, ['serve', '--config', path.join(info.dir, 'config.toml')], {
                cwd: info.dir,
                env: { ...process.env, RUST_LOG: 'info' },
                stdio: ['ignore', logFd, logFd],
            });
        }
        fs.closeSync(logFd);
        info.proc = proc;
        proc.on('exit', () => {
            writePidLedger();
        });
        writePidLedger();

        const probeUrl = `http://127.0.0.1:${info.port}/sync.php?info`;
        const deadline = Date.now() + 6000;
        let lastProbe = null;
        while (Date.now() < deadline) {
            if (proc.exitCode !== null) {
                const tail = fs.existsSync(info.logPath) ? fs.readFileSync(info.logPath, 'utf8').slice(-600) : '';
                throw new Error(`${info.kind} sync '${info.name}' exited early (${proc.exitCode}): ${tail}`);
            }
            lastProbe = await probeLocalUrl(probeUrl, 1000);
            if (lastProbe.ok) {
                return {
                    name: info.name,
                    kind: info.kind,
                    port: info.port,
                    baseUrl: `http://127.0.0.1:${info.port}`,
                    syncUrl: `http://127.0.0.1:${info.port}/sync.php`,
                    pid: proc.pid,
                    probe: lastProbe,
                };
            }
            await sleep(150);
        }
        throw new Error(`Sync '${info.name}' did not respond on ${probeUrl}: ${JSON.stringify(lastProbe)}`);
    }

    async function deployPhp(rawName, port, setupZipPath) {
        const name = validateName(rawName, 'syncName');
        const p = Number(port);
        if (!Number.isInteger(p) || p < 1024 || p > 65535) {
            throw new Error(`Invalid port: ${port}`);
        }
        const prev = syncs.get(name);
        if (prev?.proc) await terminateProc(prev.proc);

        const syncDir = path.join(syncsRoot, name);
        fs.mkdirSync(syncDir, { recursive: true });
        for (const file of ['sync.php', 'lock_handler.php', 'lock_rotation.php']) {
            const src = path.join(PHP_SYNC_SRC, file);
            if (fs.existsSync(src)) {
                fs.copyFileSync(src, path.join(syncDir, file));
            }
        }
        if (setupZipPath) {
            const absZip = path.resolve(setupZipPath);
            if (!fs.existsSync(absZip)) {
                throw new Error(`Setup ZIP not found: ${absZip}`);
            }
            execFileSync('unzip', ['-o', absZip, '-d', syncDir], { stdio: 'pipe' });
        }
        const info = {
            name,
            kind: 'php',
            port: p,
            dir: syncDir,
            logPath: path.join(syncDir, 'server.log'),
            proc: null,
        };
        syncs.set(name, info);
        return await startSyncProc(info);
    }

    async function deployRust(rawName, port, configTomlPath) {
        const name = validateName(rawName, 'syncName');
        const p = Number(port);
        if (!Number.isInteger(p) || p < 1024 || p > 65535) {
            throw new Error(`Invalid port: ${port}`);
        }
        if (!fs.existsSync(RUST_SYNC_BIN)) {
            throw new Error(`humoco-sync-server binary not found at ${RUST_SYNC_BIN}`);
        }
        const absToml = path.resolve(configTomlPath);
        if (!fs.existsSync(absToml)) {
            throw new Error(`config.toml not found: ${absToml}`);
        }
        const prev = syncs.get(name);
        if (prev?.proc) await terminateProc(prev.proc);

        const syncDir = path.join(syncsRoot, name);
        fs.mkdirSync(path.join(syncDir, 'data'), { recursive: true });
        const patched = patchRustConfigToml(fs.readFileSync(absToml, 'utf8'), p);
        fs.writeFileSync(path.join(syncDir, 'config.toml'), patched);

        const info = {
            name,
            kind: 'rust',
            port: p,
            dir: syncDir,
            logPath: path.join(syncDir, 'server.log'),
            proc: null,
        };
        syncs.set(name, info);
        return await startSyncProc(info);
    }

    async function shutdownAll() {
        if (shuttingDown) return;
        shuttingDown = true;
        for (const info of agents.values()) {
            await terminateProc(info.proc);
        }
        for (const info of syncs.values()) {
            await terminateProc(info.proc);
        }
        if (xvfbProc) {
            await terminateProc(xvfbProc);
        }
        fs.rmSync(sockPath, { force: true });
        fs.rmSync(pidsPath, { force: true });
    }

    for (const rawAgent of initialAgents) {
        spawnAgent(rawAgent);
        await sleep(300);
    }

    const server = http.createServer(async (req, res) => {
        const provided = req.headers['x-arena-token'] || '';
        if (provided !== token) {
            res.writeHead(401, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify({ ok: false, error: 'Unauthorized' }));
            return;
        }
        const chunks = [];
        for await (const c of req) chunks.push(c);
        const bodyRaw = Buffer.concat(chunks).toString('utf8');
        let body = {};
        if (bodyRaw.trim()) {
            try {
                body = JSON.parse(bodyRaw);
            } catch (e) {
                res.writeHead(400, { 'Content-Type': 'application/json' });
                res.end(JSON.stringify({ ok: false, error: `Invalid JSON: ${e.message}` }));
                return;
            }
        }

        const sendJson = (status, data) => {
            res.writeHead(status, { 'Content-Type': 'application/json' });
            res.end(JSON.stringify(data));
        };

        try {
            if (req.method === 'GET' && req.url === '/status') {
                const agentList = [];
                for (const info of agents.values()) {
                    agentList.push({
                        name: info.name,
                        pid: info.proc?.pid || null,
                        running: info.proc?.exitCode === null,
                        exitCode: info.proc?.exitCode ?? null,
                        addrFile: info.addrFile,
                        pilotReady: fs.existsSync(info.addrFile),
                        logPath: info.logPath,
                    });
                }
                const syncList = [];
                for (const info of syncs.values()) {
                    syncList.push({
                        name: info.name,
                        kind: info.kind,
                        port: info.port,
                        running: info.proc?.exitCode === null,
                        exitCode: info.proc?.exitCode ?? null,
                        baseUrl: `http://127.0.0.1:${info.port}`,
                        syncUrl: `http://127.0.0.1:${info.port}/sync.php`,
                        dir: info.dir,
                        logPath: info.logPath,
                    });
                }
                sendJson(200, {
                    ok: true,
                    dir: baseDir,
                    display,
                    headed,
                    exchangeDir,
                    agents: agentList,
                    syncs: syncList,
                });
                return;
            }
            if (req.method === 'POST' && req.url === '/spawn') {
                sendJson(200, { ok: true, agent: spawnAgent(body.name) });
                return;
            }
            if (req.method === 'POST' && req.url === '/kill') {
                sendJson(200, { ok: true, ...(await killAgent(body.name)) });
                return;
            }
            if (req.method === 'POST' && req.url === '/deploy-php') {
                sendJson(200, { ok: true, sync: await deployPhp(body.name, body.port, body.setupZipPath) });
                return;
            }
            if (req.method === 'POST' && req.url === '/deploy-rust') {
                sendJson(200, { ok: true, sync: await deployRust(body.name, body.port, body.configTomlPath) });
                return;
            }
            if (req.method === 'POST' && req.url === '/sync-stop') {
                const name = validateName(body.name, 'syncName');
                const info = syncs.get(name);
                if (!info) throw new Error(`Unknown sync '${name}'`);
                await terminateProc(info.proc);
                writePidLedger();
                sendJson(200, { ok: true, stopped: name });
                return;
            }
            if (req.method === 'POST' && req.url === '/sync-start') {
                const name = validateName(body.name, 'syncName');
                const info = syncs.get(name);
                if (!info) throw new Error(`Unknown sync '${name}'`);
                sendJson(200, { ok: true, sync: await startSyncProc(info) });
                return;
            }
            if (req.method === 'POST' && req.url === '/sync-probe') {
                const name = validateName(body.name, 'syncName');
                const info = syncs.get(name);
                if (!info) throw new Error(`Unknown sync '${name}'`);
                const probe = await probeLocalUrl(`http://127.0.0.1:${info.port}/sync.php?info`, 1500);
                sendJson(200, { ok: true, name, running: info.proc?.exitCode === null, probe });
                return;
            }
            if (req.method === 'POST' && req.url === '/stop') {
                sendJson(200, { ok: true, stopping: true });
                server.close(async () => {
                    await shutdownAll();
                    process.exit(0);
                });
                return;
            }
            sendJson(404, { ok: false, error: 'Unknown route' });
        } catch (err) {
            sendJson(500, { ok: false, error: err.message || String(err) });
        }
    });

    server.listen(sockPath, () => {
        fs.chmodSync(sockPath, 0o600);
        writePidLedger();
        console.log(`[e2e-arena] Ready: dir=${baseDir} display=${display} agents=${initialAgents.join(',') || '(none)'}`);
    });

    for (const sig of ['SIGINT', 'SIGTERM']) {
        process.on(sig, async () => {
            await shutdownAll();
            process.exit(0);
        });
    }
}

async function main() {
    const { positionals, flags } = parseArgs(process.argv.slice(2));
    const cmd = positionals[0];
    if (!cmd) usage();
    const baseDir = path.resolve(typeof flags.dir === 'string' ? flags.dir : DEFAULT_DIR);

    if (cmd === 'daemon') {
        const agents = typeof flags.agents === 'string'
            ? flags.agents.split(',').map((s) => s.trim()).filter(Boolean)
            : [];
        await runDaemon(baseDir, agents, Boolean(flags.headed));
        return;
    }

    if (cmd === 'start') {
        fs.mkdirSync(baseDir, { recursive: true });
        const logFd = fs.openSync(path.join(baseDir, 'arena.log'), 'a');
        const childArgs = [__filename, 'daemon', '--dir', baseDir];
        if (typeof flags.agents === 'string') childArgs.push('--agents', flags.agents);
        if (flags.headed) childArgs.push('--headed');
        const child = spawn(process.execPath, childArgs, {
            detached: true,
            stdio: ['ignore', logFd, logFd],
        });
        fs.closeSync(logFd);
        child.unref();

        const deadline = Date.now() + Number(flags.timeout || 15000);
        while (Date.now() < deadline) {
            try {
                const st = await arenaRequest(baseDir, 'GET', '/status');
                console.log(JSON.stringify(st, null, 2));
                return;
            } catch {
                await sleep(200);
            }
        }
        throw new Error(`Timed out waiting for arena daemon in ${baseDir}`);
    }

    if (cmd === 'wait-arena') {
        const deadline = Date.now() + Number(flags.timeout || 15000);
        while (Date.now() < deadline) {
            try {
                const st = await arenaRequest(baseDir, 'GET', '/status');
                console.log(JSON.stringify(st, null, 2));
                return;
            } catch {
                await sleep(200);
            }
        }
        throw new Error(`Timed out waiting for arena socket in ${baseDir}`);
    }

    if (cmd === 'status') {
        console.log(JSON.stringify(await arenaRequest(baseDir, 'GET', '/status'), null, 2));
        return;
    }

    if (cmd === 'spawn') {
        const name = positionals[1];
        if (!name) usage();
        console.log(JSON.stringify(await arenaRequest(baseDir, 'POST', '/spawn', { name }), null, 2));
        return;
    }

    if (cmd === 'kill') {
        const name = positionals[1];
        if (!name) usage();
        console.log(JSON.stringify(await arenaRequest(baseDir, 'POST', '/kill', { name }), null, 2));
        return;
    }

    if (cmd === 'deploy-php') {
        const [, name, port, setupZipPath] = positionals;
        if (!name || !port) usage();
        console.log(JSON.stringify(
            await arenaRequest(baseDir, 'POST', '/deploy-php', { name, port: Number(port), setupZipPath }),
            null,
            2,
        ));
        return;
    }

    if (cmd === 'deploy-rust') {
        const [, name, port, configTomlPath] = positionals;
        if (!name || !port || !configTomlPath) usage();
        console.log(JSON.stringify(
            await arenaRequest(baseDir, 'POST', '/deploy-rust', { name, port: Number(port), configTomlPath }),
            null,
            2,
        ));
        return;
    }

    if (cmd === 'sync-stop' || cmd === 'sync-start' || cmd === 'sync-probe') {
        const name = positionals[1];
        if (!name) usage();
        console.log(JSON.stringify(await arenaRequest(baseDir, 'POST', `/${cmd}`, { name }), null, 2));
        return;
    }

    if (cmd === 'stop') {
        console.log(JSON.stringify(await arenaRequest(baseDir, 'POST', '/stop', {}), null, 2));
        return;
    }

    usage();
}

main().catch((err) => {
    console.error(`[e2e-arena] ERROR: ${err.message || err}`);
    process.exit(1);
});
