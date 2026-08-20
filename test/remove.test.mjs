import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { removeBestEffort, trashBestEffort } from '../src/remove.js';

const TMP = path.join(os.tmpdir(), 'boomer-remove-test');
let pass = 0, fail = 0;
const ok = (c, m) => { if (c) { console.log('  PASS', m); pass++; } else { console.log('  FAIL', m); fail++; } };

async function build() {
  await fs.rm(TMP, { recursive: true, force: true });
  await fs.mkdir(path.join(TMP, 'appA/deep'), { recursive: true });
  await fs.mkdir(path.join(TMP, 'appB'), { recursive: true });
  await fs.mkdir(path.join(TMP, 'locked/inner'), { recursive: true });
  await fs.writeFile(path.join(TMP, 'appA/deep/f'), 'x'.repeat(1000));
  await fs.writeFile(path.join(TMP, 'appB/f'), 'x'.repeat(1000));
  await fs.writeFile(path.join(TMP, 'locked/inner/f'), 'x'.repeat(1000));
  await fs.writeFile(path.join(TMP, 'top.txt'), 'x');
}

console.log('\n1) keepRoot:true — empties contents, directory itself survives');
await build();
let r = await removeBestEffort(TMP, { keepRoot: true });
ok(await fs.stat(TMP).then(() => true).catch(() => false), 'root directory still exists');
ok((await fs.readdir(TMP)).length === 0, 'root is empty');
ok(r.skipped.length === 0, 'nothing skipped');

console.log('\n2) keepRoot:false — removes the directory itself');
await build();
r = await removeBestEffort(TMP, { keepRoot: false });
ok(await fs.stat(TMP).then(() => false).catch(() => true), 'root directory removed');

console.log('\n3) protected subtree — salvages the rest, reports only the blocked part');
await build();
await fs.chmod(path.join(TMP, 'locked'), 0o000);
r = await removeBestEffort(TMP, { keepRoot: true });
const left = await fs.readdir(TMP);
ok(!left.includes('appA') && !left.includes('appB'), 'deletable siblings were removed');
ok(left.includes('locked'), 'protected dir survived');
ok(r.skipped.length > 0 && r.skipped.every(s => s.code === 'EACCES' || s.code === 'EPERM'), 'skips reported with permission codes');
await fs.chmod(path.join(TMP, 'locked'), 0o755);

console.log('\n4) symlinks are unlinked, never followed');
await build();
const outside = path.join(os.tmpdir(), 'boomer-must-survive');
await fs.rm(outside, { recursive: true, force: true });
await fs.mkdir(outside, { recursive: true });
await fs.writeFile(path.join(outside, 'precious.txt'), 'do not delete');
await fs.symlink(outside, path.join(TMP, 'link-out'));
await removeBestEffort(TMP, { keepRoot: false });
ok(await fs.stat(path.join(outside, 'precious.txt')).then(() => true).catch(() => false),
   'target of symlink was NOT deleted');
await fs.rm(outside, { recursive: true, force: true });

console.log('\n5) trash mode — recoverable: files land in the trash dir, source is gone');
await build();
const TRASH = path.join(os.tmpdir(), 'boomer-fake-trash');
await fs.rm(TRASH, { recursive: true, force: true });
await fs.mkdir(TRASH, { recursive: true });
r = await trashBestEffort(TMP, { keepRoot: true, trashDir: TRASH });
ok((await fs.readdir(TMP)).length === 0, 'source emptied');
ok(await fs.stat(TMP).then(() => true).catch(() => false), 'keepRoot preserved the directory');
const inTrash = await fs.readdir(TRASH);
ok(inTrash.includes('appA') && inTrash.includes('appB'), 'contents are recoverable from the trash dir');
ok(await fs.stat(path.join(TRASH, 'appA/deep/f')).then(() => true).catch(() => false),
   'nested file survived the move intact');
ok(r.skipped.length === 0, 'nothing skipped');

console.log('\n6) trash mode — name collision keeps both copies');
await build();
r = await trashBestEffort(TMP, { keepRoot: true, trashDir: TRASH });
const after = await fs.readdir(TRASH);
ok(after.filter(n => n.startsWith('appA')).length === 2, 'second appA kept alongside the first, not clobbered');
await fs.rm(TRASH, { recursive: true, force: true });

await fs.rm(TMP, { recursive: true, force: true });
console.log(`\n${pass} passed, ${fail} failed\n`);
process.exit(fail ? 1 : 0);
