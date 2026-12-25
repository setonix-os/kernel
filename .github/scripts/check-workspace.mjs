// SPDX-License-Identifier: GPL-3.0-or-later
// Check every feature and target before Cargo compiles any workspace code.
import { execFileSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { join, sep } from 'node:path';
import { isDeepStrictEqual } from 'node:util';

const root = realpathSync.native(join(import.meta.dirname, '../..'));

// Each edge records the package name, Cargo kind (null means normal) and optional flag.
const edges = {
    'setonix-capability': [],
    'setonix-invocation': [['setonix-capability', null, false]],
    'setonix-kernel': [
        ['setonix-capability', null, true],
        ['setonix-invocation', null, true],
        ['setonix-memory', null, false],
    ],
    'setonix-memory': [],
    'setonix-supervision': [['setonix-capability', 'dev', false], ['setonix-invocation', 'dev', false]],
    xtask: [],
};
const directory = name => join(root, name.replace(/^setonix-/, ''));
// A feature change needs a matching entry in the lint and boot matrix.
const kernelFeatures = {
    'provoke-exception': [],
    'syscall-selftest': ['dep:setonix-capability', 'dep:setonix-invocation'],
};

function check(label, actual, expected) {
    if (!isDeepStrictEqual(actual, expected)) {
        throw new Error(`${label} expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
    }
}

export function metadata() {
    // Frozen resolution forbids both downloads and lockfile edits. Skip compiler
    // wrappers even if Cargo probes rustc while gathering target information.
    return JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--all-features', '--frozen'], {
        cwd: root,
        env: { ...process.env, RUSTC: 'rustc', RUSTC_WRAPPER: '', RUSTC_WORKSPACE_WRAPPER: '' },
        stdio: ['ignore', 'pipe', 'inherit'],
    }));
}

export function validate({ workspace_root, workspace_members, packages, resolve }) {
    check('workspace root', workspace_root, root);
    check('workspace manifest', realpathSync.native(join(root, 'Cargo.toml')), join(root, 'Cargo.toml'));
    check('packages', packages.map(p => p.name).sort(), Object.keys(edges).sort());
    const names = new Map(packages.map(p => [p.id, p.name]));
    check('distinct package IDs', names.size, packages.length);
    const ids = [...names.keys()].sort();
    check('workspace members', workspace_members.toSorted(), ids);
    check('resolved packages', resolve.nodes.map(n => n.id).sort(), ids);

    const builds = [];
    for (const pkg of packages) {
        const { name, manifest_path } = pkg;
        const dir = directory(name);
        check(`${name} manifest`, manifest_path, join(dir, 'Cargo.toml'));
        check(`${name} canonical manifest`, realpathSync.native(manifest_path), manifest_path);
        check(`${name} source`, pkg.source, null);
        check(`${name} publish`, pkg.publish, []);
        check(`${name} licence`, pkg.license, 'GPL-3.0-or-later');
        check(`${name} feature definitions`, pkg.features, name === 'setonix-kernel' ? kernelFeatures : {});
        for (const { kind, crate_types, src_path } of pkg.targets) {
            check(`${name} target ${src_path} inside ${dir}`, src_path.startsWith(dir + sep), true);
            check(`${name} canonical target`, realpathSync.native(src_path), src_path);
            check(`${name} procedural macro`, [...kind, ...crate_types].includes('proc-macro'), false);
            if (kind.includes('custom-build')) builds.push(src_path);
        }
        // Coverage loads these exact host library archives and the xtask
        // executable. A new production target needs explicit measurement.
        const binary = name === 'xtask' || name === 'setonix-kernel';
        const primary = pkg.targets.filter(t =>
            !t.kind.some(k => ['test', 'bench', 'example', 'custom-build'].includes(k))
        ).map(t => [t.name, t.kind, t.crate_types, t.src_path]);
        const kind = binary ? 'bin' : 'lib';
        const target = binary ? name : name.replaceAll('-', '_');
        check(`${name} production targets`, primary, [
            [target, [kind], [kind], join(dir, 'src', binary ? 'main.rs' : 'lib.rs')],
        ]);

        // Check declarations too. A patched registry dependency can resolve to a local package.
        const declared = pkg.dependencies.map(dep => {
            check(`${name} dependency ${dep.name} source`, [dep.source, dep.registry, dep.path], [null, null, directory(dep.name)]);
            check(`${name} dependency ${dep.name} rename or target`, [dep.rename, dep.target], [null, null]);
            return [dep.name, dep.kind, dep.optional];
        });
        const expected = edges[name].toSorted();
        check(`${name} dependencies`, declared.sort(), expected);
        const node = resolve.nodes.find(n => n.id === pkg.id);
        const resolved = node.deps.map(dep => {
            check(`${name} resolved dependency kinds for ${dep.name}`, dep.dep_kinds.length, 1);
            const [{ kind, target }] = dep.dep_kinds;
            return [names.get(dep.pkg), kind, target];
        });
        check(`${name} resolved dependencies`, resolved.sort(), expected.map(([to, kind]) => [to, kind, null]));
    }
    check('build scripts', builds, [join(root, 'kernel/build.rs')]);
}

if (import.meta.main === undefined) throw new Error('Use the pinned Node version to check the workspace');
if (import.meta.main) {
    try {
        validate(metadata());
        console.log('OK: six local Rust packages, approved dependency edges and kernel/build.rs only');
    } catch (error) {
        console.error(`Rust workspace check failed: ${error.message}`);
        process.exitCode = 1;
    }
}
