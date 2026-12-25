// SPDX-License-Identifier: GPL-3.0-or-later

import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';

const minimum = { capability: 97, invocation: 96, memory: 93, supervision: 98, xtask: 83 };
const [work, xtask, llvmCov] = process.argv.slice(2);

// Each LCOV DA record identifies a source line and its execution count.
// Count a line once, with a hit in any instantiation sufficient to cover it.
function lines(profile, objects) {
    const report = execFileSync(llvmCov, [
        'export', '-format=lcov', '-skip-functions', profile,
        ...objects.flatMap(file => ['-object', file]),
    ], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 });
    const result = new Map();
    let file;
    for (const record of report.split('\n')) {
        if (record.startsWith('SF:')) file = relative(process.cwd(), record.slice(3));
        if (!record.startsWith('DA:')) continue;
        const [, number, count] = /^DA:(\d+),(\d+)$/.exec(record);
        const key = `${file}:${number}`;
        result.set(key, result.get(key) || Number(count) > 0);
    }
    return result;
}

// No source parsing or test naming conventions. Only lines in the ordinary
// host objects can count, even when unit tests share the same source file.
const libraries = readdirSync(work).filter(file => file.endsWith('.o')).map(file => join(work, file));
const production = lines('-empty-profile', [xtask, ...libraries]);

// The reservation integration test also runs a copy of the real xtask binary.
const tests = readFileSync(join(work, 'tests.jsonl'), 'utf8').trim().split('\n').map(line => JSON.parse(line))
    .filter(row => row.reason === 'compiler-artifact' && row.profile.test && row.executable)
    .map(row => row.executable);
if (!tests.length) throw new Error('Cargo reported no host test executables');
const observed = lines(`-instr-profile=${work}/tests.profdata`, [xtask, ...tests]);

for (const [name, floor] of Object.entries(minimum)) {
    const source = [...production.keys()].filter(key => key.startsWith(`${name}/src/`));
    const hit = source.filter(key => observed.get(key)).length;
    const total = source.length;
    const percent = total ? (100 * hit / total).toFixed(2) + '%' : 'no lines';
    const pass = hit > 0 && 100 * hit >= floor * total;
    console.log(`${pass ? 'OK' : 'FAIL'} ${name}  ${hit}/${total} lines  ${percent}  minimum ${floor}%`);
    if (!pass) process.exitCode = 1;
}
