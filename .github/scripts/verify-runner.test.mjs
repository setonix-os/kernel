// SPDX-License-Identifier: GPL-3.0-or-later
import assert from 'node:assert/strict';
import test from 'node:test';
import { check } from './verify-runner.mjs';

const env = { CARGO_TARGET_DIR: '/tmp/target', CARGO_NET_OFFLINE: 'true' };
const status = ['CapInh', 'CapPrm', 'CapEff', 'CapBnd', 'CapAmb']
    .map(field => field + ':\t0000000000000000').concat('NoNewPrivs:\t1');
const mount = (path, flags) => `25 22 0:46 / ${path} ${flags} - ext4 /dev/fixture rw`;
const root = mount('/root/kernel', 'ro,relatime');

test('offline runner checks the actual checkout and all nested mounts', () => {
    const verify = mounts => check('offline', env, mounts, status, ['lo']);
    verify([root, mount('/root/kernel/src', 'ro'), mount('/root/kernel-other', 'rw')]);
    assert.throws(() => verify([]), /separate checkout/);
    assert.throws(() => verify([root, root]), /separate checkout/);
    for (const flags of ['rw', 'ro,rw', 'xro']) {
        assert.throws(() => verify([root, mount('/root/kernel/subdir', flags)]), /read-only/);
        assert.throws(() => verify([mount('/root/kernel', flags)]), /read-only/);
    }
});

test('both modes reject missing, duplicate or unsafe privilege fields', () => {
    for (const mode of ['audit', 'offline']) {
        for (const field of status) {
            const verify = lines => check(mode, env, [root], lines, ['lo']);
            assert.throws(() => verify(status.filter(line => line !== field)));
            assert.throws(() => verify(status.concat(field)));
            assert.throws(() => verify(status.map(line => line === field ? field + '1' : line)));
        }
    }
});

test('only the fixed audit command may use the network', () => {
    const network = ['lo', 'eth0'];
    check('audit', env, [root], status, network);
    assert.throws(() => check('offline', env, [root], status, network), /network/);
    assert.throws(() => check('other', env, [root], status, network), /unknown/);
    assert.throws(() => check('offline', { ...env, CARGO_NET_OFFLINE: 'false' }, [root], status, ['lo']));
});
