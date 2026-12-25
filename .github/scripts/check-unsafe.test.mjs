// SPDX-License-Identifier: GPL-3.0-or-later
import assert from 'node:assert/strict';
import test from 'node:test';
import { resolve, sep } from 'node:path';
import { fingerprints, record, sourcePath } from './check-unsafe.mjs';

const root = resolve(import.meta.dirname, '../..');
const file = 'kernel/src/arch/aarch64/mod.rs';
const span = (text, start, parent, path = file) => ({
    file_name: path,
    byte_start: start,
    byte_end: start + text.length,
    line_start: 10,
    text: [{ text }],
    expansion: parent && { span: parent },
});
const call = (arg, start) => span('body', 1, span('wrapper', 20, span(arg, start)));
const summary = (...occurrences) => {
    const sites = new Map();
    for (const [site, config = 'debug'] of occurrences) record(sites, site, 'block', config);
    return fingerprints(sites);
};

test('repeated compiler scans are stable, different macro calls are distinct', () => {
    const first = [call('argument', 50)];
    const second = [call('argument', 70)];
    assert.deepEqual(summary(first), summary(first, first));
    assert.deepEqual(summary(first, second), summary(second, first));
    assert.match(summary(first, second)[0], / 2 [a-f0-9]{64}$/);
    assert.notDeepEqual(summary(first, second), summary(first, [call('changed!', 70)]));
});

test('enabling an existing site in a new build changes the fingerprint', () => {
    const site = call('argument', 50);
    assert.notDeepEqual(summary([site]), summary([site], [site, 'release']));
    assert.deepEqual(summary([site, 'release'], [site]), summary([site], [site, 'release']));
});

test('the entire expansion chain must stay inside designated directories', () => {
    const outside = span('call', 50, null, 'kernel/src/main.rs');
    assert.throws(() => summary([outside]), /outside designated/);
    assert.throws(() => summary([span('body', 1, outside)]), /outside designated/);
    assert.throws(() => sourcePath(resolve(root, 'kernel/src/archived/a.rs')), /outside designated/);
    if (sep === '/') {
        assert.throws(() => sourcePath(resolve(root, 'kernel/src/arch\\a.rs')), /outside designated/);
    }
});
