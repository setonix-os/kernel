// SPDX-License-Identifier: GPL-3.0-or-later
// rustc resolves cfg, module paths and macros. Scan an independent check
// build with --force-warn to see unsafe sites even inside an allowed module.
// Normal Clippy, build and test commands retain their original denials.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { globSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve, sep } from 'node:path';
import { metadata, validate } from './check-workspace.mjs';

const root = realpathSync.native(resolve(import.meta.dirname, '../..'));
const baseline = join(root, '.github/unsafe-inventory.txt');
const ports = ['aarch64-unknown-none-softfloat', 'x86_64-unknown-none'];
const modes = [[], ['--features', 'provoke-exception'], ['--features', 'syscall-selftest'], ['--all-features']];

// A backslash can be a literal filename character on Unix. Only the native
// separator delimits a directory. Validate the real file, not just its name.
export function sourcePath(path) {
    const file = relative(root, path).split(sep).join('/');
    if (!/^kernel\/src\/(arch|mm)\//.test(file)) {
        throw new Error(`Unsafe Rust outside designated modules at ${file}`);
    }
    return file;
}

// Two invocations of the same macro can have identical primary spans.
// The byte offsets of every call site distinguish them during one scan.
// Store source lines and active configurations in the digest so unrelated
// line renumbering has no effect, but enabling a site in release does.
export function record(sites, primary, kind, configuration) {
    const locations = [];
    const sources = [];
    for (let span = primary; span; span = span.expansion?.span) {
        const path = resolve(root, span.file_name);
        const file = sourcePath(realpathSync.native(path));
        if (file !== sourcePath(path)) throw new Error(`Unexpected link at ${path}`);
        const source = span.text.map(line => line.text).join('\n');
        if (!source || span.byte_end <= span.byte_start) throw new Error('Empty unsafe diagnostic');
        locations.push([file, span.byte_start, span.byte_end]);
        sources.push([file, source]);
    }
    const file = locations[0][0];
    const records = sites.get(file) ?? new Map();
    const key = JSON.stringify([kind, locations]);
    const site = records.get(key) ?? { kind, sources, builds: new Set() };
    if (!records.has(key)) console.error(`${file}:${primary.line_start}: ${kind}`);
    site.builds.add(configuration);
    records.set(key, site);
    sites.set(file, records);
}

export function fingerprints(sites) {
    return [...sites.keys()].sort().map(file => {
        const records = [...sites.get(file).values()].map(({ kind, sources, builds }) =>
            JSON.stringify([kind, sources, [...builds].sort()])
        ).sort();
        const digest = createHash('sha256').update(records.join('\n')).digest('hex');
        return `${file} ${records.length} ${digest}`;
    });
}

function scan(target, flags, work, sites) {
    const raw = execFileSync('cargo', [
        'check', '--frozen', '--message-format=json', '--package', 'setonix-kernel',
        '--target', target, ...flags,
    ], {
        cwd: root, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024,
        env: {
            ...process.env, CARGO_TARGET_DIR: work, CARGO_INCREMENTAL: '0',
            CARGO_ENCODED_RUSTFLAGS: '-Dwarnings\x1f--force-warn=unsafe-code',
        },
        stdio: ['ignore', 'pipe', 'inherit'],
    });
    let count = 0;
    let finished = false;
    for (const line of raw.trim().split('\n')) {
        const { reason, message, success } = JSON.parse(line);
        if (reason === 'build-finished') finished = success === true;
        if (reason !== 'compiler-message' || message.code?.code !== 'unsafe_code') continue;
        const primary = message.spans.filter(span => span.is_primary);
        if (!primary.length) throw new Error('Unlocated unsafe diagnostic');
        for (const span of primary) {
            record(sites, span, message.message, [target, ...flags].join(' '));
            count++;
        }
    }
    if (!finished || count === 0) throw new Error(`No verified unsafe inventory for ${target} ${flags}`);
}

function inventory() {
    validate(metadata());
    const work = mkdtempSync(join(tmpdir(), 'setonix-unsafe-'));
    const sites = new Map();
    try {
        for (const target of ports) {
            for (const profile of [[], ['--release']]) {
                for (const mode of modes) scan(target, [...profile, ...mode], work, sites);
            }
        }
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
    const lines = ['# SPDX-License-Identifier: GPL-3.0-or-later',
        '# Path, distinct unsafe sites, SHA-256 of kinds, source lines, macro calls and active builds',
        ...fingerprints(sites)];
    // include_str! has a stable call site even when the assembly changes.
    // Also cover the linker scripts that determine the page boundaries.
    lines.push('# Assembly and linker scripts, SHA-256 of the entire file');
    const inputs = globSync(['kernel/src/arch/**/*.{s,S,asm}', 'kernel/link/**/*.ld'], { cwd: root });
    for (const file of inputs.sort()) {
        const path = resolve(root, file);
        if (realpathSync.native(path) !== path) throw new Error(`Unexpected link at ${file}`);
        const digest = createHash('sha256').update(readFileSync(path)).digest('hex');
        lines.push(`${file.split(sep).join('/')} ${digest}`);
    }
    return lines.join('\n') + '\n';
}

if (import.meta.main === undefined) throw new Error('Use the pinned Node version');
if (import.meta.main) main();

function main() {
    if (process.argv.length === 2) {
        const observed = inventory();
        if (observed !== readFileSync(baseline, 'utf8')) {
            console.error('Unsafe Rust changed. Inspect the sites and their safety arguments before updating the inventory.');
            console.error(observed);
            process.exitCode = 1;
        } else {
            console.log('OK: reviewed unsafe spans match across both kernel targets and profiles');
        }
    } else if (process.argv.length === 3 && process.argv[2] === '--print') {
        process.stdout.write(inventory());
    } else {
        throw new Error('Usage: node .github/scripts/check-unsafe.mjs [--print]');
    }
}
