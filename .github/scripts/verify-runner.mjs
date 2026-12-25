// SPDX-License-Identifier: GPL-3.0-or-later
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

// mountinfo field 6 describes mount options. The superblock options after
// the separator can include rw even when this particular mount is read-only.
export function check(mode, env, mounts, status, interfaces) {
    assert.ok(mode === 'offline' || mode === 'audit', 'unknown runner mode');
    const checkout = '/root/kernel';
    let roots = 0;
    for (const line of mounts) {
        const path = line.split(' ')[4];
        if (path === checkout) roots++;
        if (path === checkout || path.startsWith(checkout + '/')) {
            const flags = line.split(' ')[5].split(',');
            assert.ok(flags.includes('ro') && !flags.includes('rw'), 'checkout must be read-only');
        }
    }
    assert.equal(roots, 1, 'expected a separate checkout mount');
    assert.equal(env.CARGO_TARGET_DIR, '/tmp/target');
    for (const field of ['CapInh', 'CapPrm', 'CapEff', 'CapBnd', 'CapAmb', 'NoNewPrivs']) {
        const values = status.filter(line => line.startsWith(field + ':')).map(line => line.slice(field.length + 1).trim());
        assert.deepEqual(values, [field === 'NoNewPrivs' ? '1' : '0000000000000000'], field);
    }
    if (mode === 'offline') {
        assert.equal(env.CARGO_NET_OFFLINE, 'true');
        assert.deepEqual(interfaces, ['lo'], 'unexpected network interface');
    }
}

if (import.meta.main === undefined) throw new Error('Use the pinned Node version');
if (import.meta.main) {
    const read = path => readFileSync(path, 'utf8').trimEnd().split('\n');
    check(process.argv[2], process.env, read('/proc/self/mountinfo'),
        read('/proc/self/status'), readdirSync('/sys/class/net'));
}
