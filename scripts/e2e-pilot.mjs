#!/usr/bin/env node
// scripts/e2e-pilot.mjs
// Minimal CLI for driving real `human-money-app` instances built with `--features e2e-pilot`.

import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';

function usage() {
    console.error(`Usage:
  node scripts/e2e-pilot.mjs wait-ready <addr-file> [--timeout 30000]
  node scripts/e2e-pilot.mjs snapshot <addr-file> [--diff] [--json]
  node scripts/e2e-pilot.mjs click <addr-file> <@ref>
  node scripts/e2e-pilot.mjs fill <addr-file> <@ref> <value>
  node scripts/e2e-pilot.mjs select <addr-file> <@ref> <value-or-label>
  node scripts/e2e-pilot.mjs upload-file <addr-file> <selector-or-@ref> <file-path>
  node scripts/e2e-pilot.mjs key <addr-file> <key>
  node scripts/e2e-pilot.mjs scroll-top <addr-file>
  node scripts/e2e-pilot.mjs queue-open <addr-file> <path|null> [--append]
  node scripts/e2e-pilot.mjs queue-save <addr-file> <path|null> [--append]
  node scripts/e2e-pilot.mjs queue-clear <addr-file> [open|save|all]
  node scripts/e2e-pilot.mjs clipboard-get <addr-file>
  node scripts/e2e-pilot.mjs clipboard-set <addr-file> <text>
  node scripts/e2e-pilot.mjs resize <addr-file> <width> <height>
  node scripts/e2e-pilot.mjs screenshot <addr-file> <out.png>
  node scripts/e2e-pilot.mjs errors <addr-file> [--clear]
  node scripts/e2e-pilot.mjs eval <addr-file> <js>`);
    process.exit(2);
}

function readAddrFile(addrFile) {
    const raw = fs.readFileSync(addrFile, 'utf8').trim();
    const parts = raw.split(/\s+/);
    if (parts.length !== 2) {
        throw new Error(`Invalid pilot addr file format in ${addrFile}`);
    }
    const [endpoint, token] = parts;
    if (endpoint.startsWith('unix:')) {
        return { socketPath: endpoint.slice(5), token };
    }
    const [host, portStr] = endpoint.split(':');
    return { host, port: Number(portStr), token };
}

function pilotRequest(addrFile, method, route, body = null, binary = false) {
    const target = readAddrFile(addrFile);
    const headers = { 'X-Pilot-Token': target.token };
    let payload = null;
    if (body !== null) {
        payload = Buffer.from(JSON.stringify(body), 'utf8');
        headers['Content-Type'] = 'application/json';
        headers['Content-Length'] = String(payload.length);
    }
    return new Promise((resolve, reject) => {
        const opts = target.socketPath
            ? { socketPath: target.socketPath, path: route, method, headers }
            : { host: target.host, port: target.port, path: route, method, headers };
        const req = http.request(opts, (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => {
                const buf = Buffer.concat(chunks);
                const status = res.statusCode || 0;
                if (binary) {
                    if (status < 200 || status >= 300) {
                        reject(new Error(`HTTP ${status}: ${buf.toString('utf8')}`));
                        return;
                    }
                    resolve(buf);
                    return;
                }
                let data;
                try {
                    data = JSON.parse(buf.toString('utf8'));
                } catch {
                    reject(new Error(`HTTP ${status}: ${buf.toString('utf8')}`));
                    return;
                }
                if (status < 200 || status >= 300 || data.ok === false) {
                    reject(new Error(data.error || `HTTP ${status}`));
                    return;
                }
                resolve(data);
            });
        });
        req.on('error', reject);
        if (payload) req.write(payload);
        req.end();
    });
}

async function pilotEval(addrFile, js, timeoutMs = 15000) {
    const res = await pilotRequest(addrFile, 'POST', '/eval', { js, timeout_ms: timeoutMs });
    return res.value;
}

// Ensures error/console capture & virtual clipboard are installed once per page load.
const BOOTSTRAP_JS = `
if (!window.__HUMOCO_E2E_BOOTSTRAPPED__) {
    window.__HUMOCO_E2E_BOOTSTRAPPED__ = true;
    window.__HUMOCO_E2E_ERRORS__ = [];
    window.__HUMOCO_E2E_REFS__ = new Map();
    if (!window.__HUMOCO_E2E_CLIPBOARD__) {
        window.__HUMOCO_E2E_CLIPBOARD__ = { enabled: true, text: '' };
    }
    const origError = console.error.bind(console);
    console.error = (...args) => {
        try {
            window.__HUMOCO_E2E_ERRORS__.push({
                kind: 'console.error',
                message: args.map((a) => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ').slice(0, 500),
            });
            if (window.__HUMOCO_E2E_ERRORS__.length > 100) window.__HUMOCO_E2E_ERRORS__.shift();
        } catch {}
        origError(...args);
    };
    window.addEventListener('error', (ev) => {
        window.__HUMOCO_E2E_ERRORS__.push({
            kind: 'window.error',
            message: String(ev.message || ev.error || 'Unknown error').slice(0, 500),
        });
    });
    window.addEventListener('unhandledrejection', (ev) => {
        window.__HUMOCO_E2E_ERRORS__.push({
            kind: 'unhandledrejection',
            message: String(ev.reason?.stack || ev.reason || 'Unhandled rejection').slice(0, 500),
        });
    });
}
`;

// Honest human-visible DOM snapshot + elementFromPoint occlusion check + layout anomaly probe.
const SNAPSHOT_JS = `
${BOOTSTRAP_JS}
const vw = window.innerWidth;
const vh = window.innerHeight;

function isStyleHidden(el) {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) return true;
    return false;
}

function isHiddenOrAriaHidden(el) {
    let cur = el;
    while (cur && cur.nodeType === 1) {
        if (cur.getAttribute('aria-hidden') === 'true' || cur.hasAttribute('inert')) return true;
        if (isStyleHidden(cur)) return true;
        cur = cur.parentElement;
    }
    return false;
}

function getEffectiveRect(el) {
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return null;
    return r;
}

function isStickyElement(node) {
    let cur = node;
    while (cur && cur !== document.body && cur !== document.documentElement) {
        if (getComputedStyle(cur).position === 'sticky') return true;
        cur = cur.parentElement;
    }
    return false;
}

function hitTestPoint(el, x, y) {
    if (x < 0 || y < 0 || x >= vw || y >= vh) return { inViewport: false, occluded: false, blocker: null, stickyBlocked: false };
    const top = document.elementFromPoint(x, y);
    if (!top) return { inViewport: true, occluded: true, blocker: 'none', stickyBlocked: false };
    if (top === el || el.contains(top) || top.contains(el)) {
        if (top !== el && !el.contains(top)) {
            const stack = document.elementsFromPoint(x, y);
            const elIdx = stack.indexOf(el);
            if (elIdx === 0) return { inViewport: true, occluded: false, blocker: null, stickyBlocked: false };
            const above = elIdx > 0 ? stack.slice(0, elIdx) : stack.slice(0, 1);
            const realBlocker = above.find((a) => !a.contains(el) && !el.contains(a));
            if (realBlocker) {
                const desc = (realBlocker.getAttribute('role') || realBlocker.tagName.toLowerCase()) +
                    (realBlocker.getAttribute('aria-label') ? ' "' + realBlocker.getAttribute('aria-label') + '"' : '');
                return { inViewport: true, occluded: true, blocker: desc, stickyBlocked: isStickyElement(realBlocker) };
            }
        }
        return { inViewport: true, occluded: false, blocker: null, stickyBlocked: false };
    }
    const desc = (top.getAttribute('role') || top.tagName.toLowerCase()) +
        (top.getAttribute('aria-label') ? ' "' + top.getAttribute('aria-label') + '"' : '');
    return { inViewport: true, occluded: true, blocker: desc, stickyBlocked: isStickyElement(top) };
}

function isPointOutsideScrollAncestors(el, x, y) {
    let cur = el.parentElement;
    while (cur && cur !== document.body && cur !== document.documentElement) {
        const st = getComputedStyle(cur);
        const scrollsY = (st.overflowY === 'auto' || st.overflowY === 'scroll') && cur.scrollHeight > cur.clientHeight + 2;
        const scrollsX = (st.overflowX === 'auto' || st.overflowX === 'scroll') && cur.scrollWidth > cur.clientWidth + 2;
        if (scrollsY || scrollsX) {
            const ar = cur.getBoundingClientRect();
            if ((scrollsY && (y <= ar.top + 1 || y >= ar.bottom - 1)) || (scrollsX && (x <= ar.left + 1 || x >= ar.right - 1))) {
                return true;
            }
        }
        cur = cur.parentElement;
    }
    return false;
}

function checkVisibilityAndOcclusion(el) {
    const r = getEffectiveRect(el);
    if (!r) return { visible: false, occluded: false, outOfViewport: false, blocker: null };
    // Ignore elements inside closed off-canvas fixed drawers (horizontally slid outside viewport)
    if (r.right <= 0 || r.left >= vw) {
        let cur = el;
        while (cur && cur.nodeType === 1) {
            if (getComputedStyle(cur).position === 'fixed') {
                return { visible: false, occluded: false, outOfViewport: true, blocker: null };
            }
            cur = cur.parentElement;
        }
    }
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    const fullyOutside = r.right <= 0 || r.left >= vw || r.bottom <= 0 || r.top >= vh;
    if (fullyOutside || isPointOutsideScrollAncestors(el, cx, cy)) {
        return { visible: true, occluded: false, outOfViewport: true, blocker: null, rect: r };
    }
    const clampedX = Math.min(Math.max(cx, 1), vw - 1);
    const clampedY = Math.min(Math.max(cy, 1), vh - 1);
    const hit = hitTestPoint(el, clampedX, clampedY);
    if (hit.occluded && hit.stickyBlocked && !isStickyElement(el)) {
        return { visible: true, occluded: false, outOfViewport: true, stickyBlocked: true, blocker: hit.blocker, rect: r };
    }
    return { visible: true, occluded: hit.occluded, outOfViewport: false, stickyBlocked: Boolean(hit.stickyBlocked), blocker: hit.blocker, rect: r };
}

function isInteractive(el) {
    const tag = el.tagName.toLowerCase();
    if (['button', 'a', 'input', 'textarea', 'select'].includes(tag)) return true;
    const role = (el.getAttribute('role') || '').toLowerCase();
    if (['button', 'link', 'tab', 'checkbox', 'radio', 'switch', 'menuitem', 'option', 'combobox'].includes(role)) return true;
    if (el.hasAttribute('tabindex') && el.getAttribute('tabindex') !== '-1') return true;
    return false;
}

function cleanText(s) {
    return (s || '').replace(/\\s+/g, ' ').trim();
}

function getAccessibleName(el) {
    const aria = el.getAttribute('aria-label');
    if (aria) return cleanText(aria);
    const labelledBy = el.getAttribute('aria-labelledby');
    if (labelledBy) {
        const txt = labelledBy.split(/\\s+/).map((id) => cleanText(document.getElementById(id)?.innerText)).filter(Boolean).join(' ');
        if (txt) return txt;
    }
    if (el.id) {
        const lbl = document.querySelector('label[for="' + CSS.escape(el.id) + '"]');
        if (lbl) {
            const txt = cleanText(lbl.innerText);
            if (txt) return txt;
        }
    }
    const parentLabel = el.closest('label');
    if (parentLabel) {
        const clone = parentLabel.cloneNode(true);
        clone.querySelectorAll('input,select,textarea').forEach((n) => n.remove());
        const txt = cleanText(clone.textContent);
        if (txt) return txt;
    }
    const ph = el.getAttribute('placeholder');
    const title = el.getAttribute('title');
    if (['input', 'textarea', 'select'].includes(el.tagName.toLowerCase())) {
        return cleanText(ph || title || el.getAttribute('name') || '');
    }
    return cleanText(el.innerText || title || ph || '');
}

// Determine topmost visible modal/dialog if any
const activeModals = Array.from(document.querySelectorAll('dialog[open], [role="dialog"], [aria-modal="true"]'))
    .filter((m) => !isHiddenOrAriaHidden(m) && getEffectiveRect(m));
const topModal = activeModals.length > 0 ? activeModals[activeModals.length - 1] : null;

const refs = new Map();
let refCounter = 1;
const lines = [];
const anomalies = [];
const emittedTextSet = new Set();

function recordAnomaly(kind, detail) {
    if (anomalies.length < 40) anomalies.push({ kind, detail });
}

function describeInteractive(el, vis) {
    const ref = '@e' + (refCounter++);
    refs.set(ref, el);
    const tag = el.tagName.toLowerCase();
    const role = (el.getAttribute('role') || (tag === 'a' ? 'link' : tag === 'textarea' ? 'textbox' : tag)).toLowerCase();
    const type = tag === 'input' ? (el.getAttribute('type') || 'text') : '';
    const name = getAccessibleName(el);
    const parts = [type ? role + '(' + type + ')' : role];
    if (name) parts.push(JSON.stringify(name.slice(0, 140)));
    if (tag === 'input' || tag === 'textarea') {
        if (type === 'checkbox' || type === 'radio') {
            parts.push(el.checked ? 'checked' : 'unchecked');
        } else if (type === 'password') {
            parts.push('value=' + JSON.stringify(el.value ? '•'.repeat(Math.min(el.value.length, 12)) : ''));
        } else {
            parts.push('value=' + JSON.stringify((el.value || '').slice(0, 100)));
        }
    } else if (tag === 'select') {
        const opt = el.options[el.selectedIndex];
        parts.push('selected=' + JSON.stringify(opt ? cleanText(opt.text) : el.value));
    }
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') parts.push('disabled');
    if (el.getAttribute('aria-selected') === 'true') parts.push('selected');
    if (el.getAttribute('aria-expanded') !== null) parts.push('expanded=' + el.getAttribute('aria-expanded'));
    if (el.getAttribute('aria-pressed') === 'true') parts.push('pressed');
    if (vis.outOfViewport) parts.push('[OFFSCREEN]');
    parts.push('[' + ref + ']');
    return '- ' + parts.join(' ');
}

function getPrimaryScrollInfo() {
    const candidates = [];
    const mainEl = document.querySelector('main');
    if (mainEl) candidates.push(mainEl);
    if (document.scrollingElement) candidates.push(document.scrollingElement);
    for (const node of document.querySelectorAll('div, section')) {
        const st = getComputedStyle(node);
        if ((st.overflowY === 'auto' || st.overflowY === 'scroll') && node.scrollHeight > node.clientHeight + 2) {
            candidates.push(node);
        }
    }
    let best = null;
    for (const c of candidates) {
        const top = Math.round(c.scrollTop || 0);
        const maxTop = Math.max(0, Math.round((c.scrollHeight || 0) - (c.clientHeight || 0)));
        if (!best || top > best.top || (best.top === 0 && maxTop > best.maxTop)) {
            best = { top, maxTop };
        }
    }
    const top = best ? best.top : Math.round(window.scrollY || 0);
    const maxTop = best ? best.maxTop : 0;
    const percent = maxTop > 0 ? Math.min(100, Math.round((top / maxTop) * 100)) : 0;
    return { top, maxTop, percent, scrolled: top > 4 };
}

const scrollInfo = getPrimaryScrollInfo();

function walk(root, insideModalOnly) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
    let node;
    while ((node = walker.nextNode())) {
        if (node.nodeType === Node.ELEMENT_NODE) {
            const el = node;
            if (isHiddenOrAriaHidden(el)) continue;
            if (insideModalOnly && topModal && !topModal.contains(el)) continue;

            const tag = el.tagName.toLowerCase();
            if (['script', 'style', 'noscript', 'svg', 'path'].includes(tag)) continue;

            const vis = checkVisibilityAndOcclusion(el);
            if (!vis.visible) continue;

            // Detect text clipping/overflow on visible blocks & buttons
            if (!vis.occluded && !vis.outOfViewport) {
                const st = getComputedStyle(el);
                if (
                    (st.overflowX === 'hidden' || st.overflowX === 'clip') &&
                    el.clientWidth > 20 &&
                    el.scrollWidth > el.clientWidth + 4 &&
                    cleanText(el.innerText).length > 0
                ) {
                    recordAnomaly('clipped_horizontal', tag + ' ' + JSON.stringify(cleanText(el.innerText).slice(0, 80)));
                }
            }

            if (isInteractive(el)) {
                if (vis.occluded) {
                    const nm = getAccessibleName(el).slice(0, 60);
                    if (!topModal || topModal.contains(el)) {
                        const kind = vis.stickyBlocked && scrollInfo.scrolled ? 'scrolled_sticky_overlap' : 'occluded_interactive';
                        recordAnomaly(kind, tag + ' ' + JSON.stringify(nm) + ' blocked by ' + vis.blocker);
                    }
                    continue;
                }
                lines.push(describeInteractive(el, vis));
                continue;
            }

            // Semantic landmarks / alerts / headings
            const role = (el.getAttribute('role') || '').toLowerCase();
            if (/^h[1-6]$/.test(tag) && !vis.occluded) {
                const txt = cleanText(el.innerText);
                if (txt) {
                    emittedTextSet.add(txt);
                    lines.push('# ' + tag.toUpperCase() + ': ' + txt);
                }
            } else if ((role === 'alert' || role === 'status') && !vis.occluded) {
                const txt = cleanText(el.innerText);
                if (txt && !emittedTextSet.has(txt)) {
                    emittedTextSet.add(txt);
                    lines.push('[' + role.toUpperCase() + '] ' + txt);
                }
            }
        } else if (node.nodeType === Node.TEXT_NODE) {
            const txt = cleanText(node.nodeValue);
            if (!txt) continue;
            const parent = node.parentElement;
            if (!parent || isHiddenOrAriaHidden(parent)) continue;
            if (insideModalOnly && topModal && !topModal.contains(parent)) continue;
            if (parent.closest('button, a, select, option, h1, h2, h3, h4, h5, h6, [role="alert"], [role="status"], [role="button"], [role="tab"]')) {
                continue;
            }
            const vis = checkVisibilityAndOcclusion(parent);
            if (!vis.visible || vis.occluded) continue;
            if (/\\{\\{[^}]+\\}\\}/.test(txt)) {
                recordAnomaly('raw_i18n_placeholder', txt.slice(0, 100));
            }
            if (!emittedTextSet.has(txt)) {
                emittedTextSet.add(txt);
                lines.push('  ' + txt + (vis.outOfViewport ? ' [OFFSCREEN]' : ''));
            }
        }
    }
}

walk(topModal || document.body, Boolean(topModal));

// Document-level horizontal overflow check
const docOverflow = document.documentElement.scrollWidth - vw;
if (docOverflow > 2) {
    recordAnomaly('document_horizontal_overflow', 'scrollWidth=' + document.documentElement.scrollWidth + ' > viewport=' + vw);
}

window.__HUMOCO_E2E_REFS__ = refs;

return {
    title: document.title,
    viewport: { width: vw, height: vh },
    scroll: scrollInfo,
    activeModal: topModal ? cleanText(topModal.getAttribute('aria-label') || topModal.querySelector('h1,h2,h3')?.innerText || 'Modal') : null,
    lines,
    anomalies,
    errorCount: (window.__HUMOCO_E2E_ERRORS__ || []).length,
    recentErrors: (window.__HUMOCO_E2E_ERRORS__ || []).slice(-5),
};
`;

function computeSimpleDiff(prevLines, nextLines) {
    const prevSet = new Set(prevLines);
    const nextSet = new Set(nextLines);
    const removed = prevLines.filter((l) => !nextSet.has(l)).map((l) => `- ${l}`);
    const added = nextLines.filter((l) => !prevSet.has(l)).map((l) => `+ ${l}`);
    return [...removed, ...added];
}

async function main() {
    const [, , cmd, addrFile, ...rest] = process.argv;
    if (!cmd || !addrFile) usage();

    if (cmd === 'wait-ready') {
        const timeoutIdx = rest.indexOf('--timeout');
        const timeoutMs = timeoutIdx >= 0 ? Number(rest[timeoutIdx + 1] || 30000) : 30000;
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            try {
                if (fs.existsSync(addrFile)) {
                    const h = await pilotRequest(addrFile, 'GET', '/health');
                    if (h.ok && h.windowReady) {
                        // Also wait until React root rendered non-empty content
                        const ready = await pilotEval(addrFile, 'return Boolean(document.body && document.body.innerText.trim().length > 0);', 5000);
                        if (ready) {
                            console.log('READY');
                            return;
                        }
                    }
                }
            } catch {
                // Retry until deadline
            }
            await new Promise((r) => setTimeout(r, 250));
        }
        throw new Error(`Timed out waiting for pilot ready (${addrFile})`);
    }

    if (cmd === 'snapshot') {
        const wantDiff = rest.includes('--diff');
        const wantJson = rest.includes('--json');
        const snap = await pilotEval(addrFile, SNAPSHOT_JS);
        const cachePath = `${addrFile}.last-snapshot.json`;
        let prev = null;
        if (fs.existsSync(cachePath)) {
            try {
                prev = JSON.parse(fs.readFileSync(cachePath, 'utf8'));
            } catch {
                prev = null;
            }
        }
        fs.writeFileSync(cachePath, JSON.stringify(snap, null, 2));

        if (wantJson) {
            console.log(JSON.stringify(snap, null, 2));
            return;
        }

        const scrollTag = snap.scroll
            ? ` | scroll=${snap.scroll.top}/${snap.scroll.maxTop}px (${snap.scroll.percent}%)${snap.scroll.scrolled ? ' [SCROLLED]' : ''}`
            : '';
        console.log(`=== ${snap.title || 'App'} (${snap.viewport.width}x${snap.viewport.height})${scrollTag}${snap.activeModal ? ` | MODAL: ${snap.activeModal}` : ''} ===`);
        if (wantDiff && prev?.lines) {
            const diff = computeSimpleDiff(prev.lines, snap.lines);
            console.log(diff.length ? diff.join('\n') : '(no visible text changes)');
        } else {
            console.log(snap.lines.join('\n'));
        }
        if (snap.anomalies.length > 0) {
            console.log('\n--- LAYOUT ANOMALIES ---');
            for (const a of snap.anomalies) {
                console.log(`[${a.kind}] ${a.detail}`);
            }
        }
        if (snap.recentErrors.length > 0) {
            console.log(`\n--- CONSOLE/RUNTIME ERRORS (${snap.errorCount} total) ---`);
            for (const e of snap.recentErrors) {
                console.log(`[${e.kind}] ${e.message}`);
            }
        }
        return;
    }

    if (cmd === 'click') {
        const ref = rest[0];
        if (!ref) usage();
        const res = await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS}
            const el = window.__HUMOCO_E2E_REFS__?.get(${JSON.stringify(ref)});
            if (!el || !document.contains(el)) throw new Error('Element ref not found or detached: ' + ${JSON.stringify(ref)});
            el.scrollIntoView({ block: 'center', inline: 'center' });
            const r = el.getBoundingClientRect();
            const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
            if (top && top !== el && !el.contains(top) && !top.contains(el)) {
                throw new Error('Element ' + ${JSON.stringify(ref)} + ' is occluded by ' + top.tagName.toLowerCase());
            }
            el.focus?.();
            el.click();
            await new Promise((res) => setTimeout(res, 120));
            return { clicked: ${JSON.stringify(ref)}, tag: el.tagName.toLowerCase() };`
        );
        console.log(JSON.stringify(res));
        return;
    }

    if (cmd === 'fill') {
        const [ref, ...valParts] = rest;
        if (!ref) usage();
        const value = valParts.join(' ');
        const res = await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS}
            const el = window.__HUMOCO_E2E_REFS__?.get(${JSON.stringify(ref)});
            if (!el || !document.contains(el)) throw new Error('Element ref not found or detached: ' + ${JSON.stringify(ref)});
            el.scrollIntoView({ block: 'center', inline: 'center' });
            el.focus?.();
            const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
            const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
            if (setter) setter.call(el, ${JSON.stringify(value)});
            else el.value = ${JSON.stringify(value)};
            el.dispatchEvent(new Event('input', { bubbles: true }));
            el.dispatchEvent(new Event('change', { bubbles: true }));
            await new Promise((res) => setTimeout(res, 80));
            return { filled: ${JSON.stringify(ref)}, length: el.value.length };`
        );
        console.log(JSON.stringify(res));
        return;
    }

    if (cmd === 'select') {
        const [ref, ...valParts] = rest;
        if (!ref) usage();
        const target = valParts.join(' ');
        const res = await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS}
            const el = window.__HUMOCO_E2E_REFS__?.get(${JSON.stringify(ref)});
            if (!el || el.tagName !== 'SELECT') throw new Error('Select ref not found: ' + ${JSON.stringify(ref)});
            const wanted = ${JSON.stringify(target)};
            const opt = Array.from(el.options).find((o) => o.value === wanted || o.text.trim() === wanted || o.text.trim().includes(wanted));
            if (!opt) throw new Error('Option not found: ' + wanted);
            const setter = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')?.set;
            if (setter) setter.call(el, opt.value);
            else el.value = opt.value;
            el.dispatchEvent(new Event('input', { bubbles: true }));
            el.dispatchEvent(new Event('change', { bubbles: true }));
            await new Promise((res) => setTimeout(res, 80));
            return { selected: opt.value, label: opt.text.trim() };`
        );
        console.log(JSON.stringify(res));
        return;
    }

    if (cmd === 'upload-file') {
        const [target, ...pathParts] = rest;
        const rawFilePath = pathParts.join(' ');
        if (!target || !rawFilePath) usage();
        const absPath = path.resolve(rawFilePath);
        const bytes = fs.readFileSync(absPath);
        const base64 = bytes.toString('base64');
        const fileName = path.basename(absPath);
        const ext = path.extname(fileName).toLowerCase();
        const mime =
            ext === '.png'
                ? 'image/png'
                : ext === '.webp'
                  ? 'image/webp'
                  : ext === '.jpg' || ext === '.jpeg'
                    ? 'image/jpeg'
                    : ext === '.json' || ext === '.hmcard'
                      ? 'application/json'
                      : 'application/octet-stream';
        const res = await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS}
            const target = ${JSON.stringify(target)};
            const el = target.startsWith('@')
                ? window.__HUMOCO_E2E_REFS__?.get(target)
                : document.querySelector(target);
            if (!el || el.tagName !== 'INPUT' || el.type !== 'file') {
                throw new Error('File input not found for target: ' + target);
            }
            const bin = atob(${JSON.stringify(base64)});
            const arr = new Uint8Array(bin.length);
            for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
            const file = new File([arr], ${JSON.stringify(fileName)}, { type: ${JSON.stringify(mime)} });
            const dt = new DataTransfer();
            dt.items.add(file);
            el.files = dt.files;
            el.dispatchEvent(new Event('change', { bubbles: true }));
            await new Promise((r) => setTimeout(r, 150));
            return { ok: true, fileName: ${JSON.stringify(fileName)}, size: arr.length };`
        );
        console.log(JSON.stringify(res));
        return;
    }

    if (cmd === 'key') {
        const key = rest[0];
        if (!key) usage();
        await pilotEval(
            addrFile,
            `const target = document.activeElement || document.body;
            target.dispatchEvent(new KeyboardEvent('keydown', { key: ${JSON.stringify(key)}, bubbles: true }));
            target.dispatchEvent(new KeyboardEvent('keyup', { key: ${JSON.stringify(key)}, bubbles: true }));
            await new Promise((res) => setTimeout(res, 80));
            return true;`
        );
        console.log(`KEY ${key}`);
        return;
    }

    if (cmd === 'scroll-top') {
        const res = await pilotEval(
            addrFile,
            `window.scrollTo(0, 0);
            if (document.scrollingElement) document.scrollingElement.scrollTop = 0;
            const main = document.querySelector('main');
            if (main) main.scrollTop = 0;
            let resetCount = 0;
            for (const el of document.querySelectorAll('main, div, section')) {
                const st = getComputedStyle(el);
                if ((st.overflowY === 'auto' || st.overflowY === 'scroll') && el.scrollTop > 0) {
                    el.scrollTop = 0;
                    resetCount++;
                }
            }
            await new Promise((r) => setTimeout(r, 80));
            return { ok: true, resetCount };`
        );
        console.log(JSON.stringify(res));
        return;
    }

    if (cmd === 'queue-clear') {
        const scope = rest[0] || 'all';
        if (!['open', 'save', 'all'].includes(scope)) usage();
        const remaining = await pilotEval(
            addrFile,
            `const q = Array.isArray(window.__HUMOCO_E2E_DIALOG_QUEUE__) ? window.__HUMOCO_E2E_DIALOG_QUEUE__ : [];
            window.__HUMOCO_E2E_DIALOG_QUEUE__ = ${JSON.stringify(scope)} === 'all' ? [] : q.filter((item) => item && item.kind !== ${JSON.stringify(scope)});
            return window.__HUMOCO_E2E_DIALOG_QUEUE__.length;`
        );
        console.log(JSON.stringify({ cleared: scope, queueLength: remaining }));
        return;
    }

    if (cmd === 'queue-open' || cmd === 'queue-save') {
        const append = rest.includes('--append');
        const rawPath = rest.find((arg) => arg !== '--append');
        if (rawPath === undefined) usage();
        const resolved = rawPath === 'null' ? null : path.resolve(rawPath);
        const kind = cmd === 'queue-open' ? 'open' : 'save';
        const len = await pilotEval(
            addrFile,
            `const prev = Array.isArray(window.__HUMOCO_E2E_DIALOG_QUEUE__) ? window.__HUMOCO_E2E_DIALOG_QUEUE__ : [];
            const next = ${append ? 'prev' : `prev.filter((item) => item && item.kind !== ${JSON.stringify(kind)})`};
            next.push({ kind: ${JSON.stringify(kind)}, path: ${JSON.stringify(resolved)} });
            window.__HUMOCO_E2E_DIALOG_QUEUE__ = next;
            return next.length;`
        );
        console.log(JSON.stringify({ queued: kind, path: resolved, append, queueLength: len }));
        return;
    }

    if (cmd === 'clipboard-get') {
        const text = await pilotEval(addrFile, `${BOOTSTRAP_JS} return window.__HUMOCO_E2E_CLIPBOARD__.text;`);
        console.log(text);
        return;
    }

    if (cmd === 'clipboard-set') {
        const text = rest.join(' ');
        await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS} window.__HUMOCO_E2E_CLIPBOARD__.text = ${JSON.stringify(text)}; return true;`
        );
        console.log('OK');
        return;
    }

    if (cmd === 'resize') {
        const width = Number(rest[0]);
        const height = Number(rest[1]);
        if (!Number.isFinite(width) || !Number.isFinite(height)) usage();
        await pilotRequest(addrFile, 'POST', '/resize', { width, height });
        console.log(`RESIZED ${width}x${height}`);
        return;
    }

    if (cmd === 'screenshot') {
        const outPath = rest[0];
        if (!outPath) usage();
        const png = await pilotRequest(addrFile, 'GET', '/screenshot', null, true);
        fs.mkdirSync(path.dirname(path.resolve(outPath)), { recursive: true });
        fs.writeFileSync(outPath, png);
        console.log(`SAVED ${path.resolve(outPath)} (${png.length} bytes)`);
        return;
    }

    if (cmd === 'errors') {
        const clear = rest.includes('--clear');
        const errs = await pilotEval(
            addrFile,
            `${BOOTSTRAP_JS}
            const out = [...window.__HUMOCO_E2E_ERRORS__];
            if (${clear ? 'true' : 'false'}) window.__HUMOCO_E2E_ERRORS__ = [];
            return out;`
        );
        console.log(JSON.stringify(errs, null, 2));
        return;
    }

    if (cmd === 'eval') {
        const js = rest.join(' ');
        if (!js) usage();
        const val = await pilotEval(addrFile, js);
        console.log(JSON.stringify(val, null, 2));
        return;
    }

    usage();
}

main().catch((err) => {
    console.error(`[e2e-pilot] ERROR: ${err.message || err}`);
    process.exit(1);
});
