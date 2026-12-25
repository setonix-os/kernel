// SPDX-License-Identifier: GPL-3.0-or-later
import assert from 'node:assert/strict';
import test from 'node:test';
import { metadata, validate } from './check-workspace.mjs';

// Use the frozen workspace as the fixture. Mutate only in memory.
const fixture = metadata();
test('current dependency graph', () => validate(fixture));

function rejects(label, mutate, reason) {
    test(label, () => {
        const data = structuredClone(fixture);
        const byName = name => data.packages.find(pkg => pkg.name === name);
        mutate(data, byName('setonix-supervision'), byName('setonix-kernel'));
        assert.throws(() => validate(data), reason);
    });
}

rejects('extra package', (m, p) => m.packages.push({ ...p, name: 'other' }), /packages/);
rejects('missing package', m => m.packages.pop(), /packages/);
rejects('duplicate member', m => m.workspace_members.fill(m.workspace_members[0]), /workspace members/);
rejects('git source', (_, p) => p.source = 'git+https://example.invalid/repo', /source/);
rejects('publish enabled', (_, p) => p.publish = null, /publish/);
rejects('changed licence', (_, p) => p.license = 'MIT', /licence/);
rejects('diagnostic enabled by default', (_, p, k) => k.features.default = ['syscall-selftest'], /feature definitions/);
rejects('unchecked feature', (_, p) => p.features.unchecked = [], /feature definitions/);
rejects('different manifest', (_, p, k) => p.manifest_path = k.manifest_path, /manifest/);
rejects('different crate target', (_, p, k) => p.targets.push(k.targets[0]), /inside/);
rejects('procedural macro', (_, p) => p.targets[0].crate_types = ['proc-macro'], /procedural macro/);
rejects('extra build script', (_, p) => p.targets.push({ ...p.targets[0], kind: ['custom-build'] }), /build scripts/);
rejects('unmeasured production target', (_, p) => p.targets.push({ ...p.targets[0], kind: ['bin'] }), /production targets/);
rejects('registry dependency', (_, p) => p.dependencies[0].source = 'registry+https://example.invalid', /source/);
rejects('redirected path', (_, p) => p.dependencies[0].path = p.dependencies[1].path, /source/);
rejects('dev dependency promoted', (_, p) => p.dependencies[0].kind = null, /dependencies/);
rejects('new build dependency', (_, p) => p.dependencies[0].kind = 'build', /dependencies/);
rejects('optional edge promoted', (_, p, k) => k.dependencies.find(d => d.optional).optional = false, /dependencies/);
rejects('extra resolved edge', (m, p) => {
    const node = m.resolve.nodes.find(n => n.id === p.id);
    node.deps.push(node.deps[0]);
}, /resolved dependencies/);
