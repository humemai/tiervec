'use strict';
// Tests of the Node binding: the API, the errors, and golden directories that the Java build wrote.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { FlatIndex, IvfIndex, TieredIndex } = require('..');

const CONFORMANCE = path.resolve(__dirname, '..', '..', '..', 'conformance', 'cases');
const MASK = (1n << 64n) - 1n;

function mix(z) {
  z = (z + 0x9e3779b97f4a7c15n) & MASK;
  z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK;
  z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK;
  return z ^ (z >> 31n);
}

// the vector of the conformance set: a pure function of a seed and an id (docs/CONFORMANCE.md)
function vec(seed, id, dim) {
  let x = ((BigInt(seed) << 32n) + BigInt(id)) & MASK;
  const out = new Float32Array(dim);
  for (let i = 0; i < dim; i++) {
    x = mix(x);
    out[i] = (Number(x >> 40n) - (1 << 23)) / (1 << 23);
  }
  return out;
}

function tmp() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'tiervec-node-'));
}

test('flat: exact scan, filter, delete, replace', () => {
  const flat = new FlatIndex(4, 'l2');
  for (let i = 0; i < 200; i++) flat.add(i, vec(1, i, 4));
  assert.equal(flat.size, 200);
  assert.equal(flat.dim, 4);
  const q = vec(1, 42, 4);
  const top = flat.search(q, 5)[0];
  assert.equal(top.id, 42);
  assert.equal(top.score + 0, 0); // the score of L2 is minus the distance, so it is -0
  const evens = flat.search(q, 200).filter((h) => h.id % 2 === 0).slice(0, 5).map((h) => h.id);
  assert.deepEqual(flat.search(q, 5, (id) => id % 2 === 0).map((h) => h.id), evens);
  assert.equal(flat.delete(42), true);
  assert.equal(flat.delete(42), false);
  assert.ok(!flat.search(q, 5).some((h) => h.id === 42));
  flat.add(7, [9, 9, 9, 9]);
  assert.equal(flat.size, 199);
  assert.equal(flat.search([9, 9, 9, 9], 1)[0].id, 7);
});

test('errors are exceptions', () => {
  assert.throws(() => new FlatIndex(3, 'manhattan'), /unknown metric/);
  assert.throws(() => new FlatIndex(0), /dim/);
  const flat = new FlatIndex(3);
  assert.throws(() => flat.add(1, [1, 2]), /dim/);
  assert.throws(() => flat.add(2 ** 60, [1, 2, 3]), /safe integer/);
  assert.throws(() => FlatIndex.load('no-such-file.flat'), /no-such-file/);
});

test('a filter that throws throws in the search', () => {
  const flat = new FlatIndex(2);
  flat.add(1, [0, 0]);
  assert.throws(() => flat.search([0, 0], 1, () => { throw new RangeError('no'); }), /no/);
});

for (const quant of ['none', 'sq8', 'binary']) {
  test(`flat ${quant}: save and load`, () => {
    const flat = new FlatIndex(16, 'cosine', quant);
    for (let i = 0; i < 700; i++) flat.add(i, vec(2, i, 16));
    const file = path.join(tmp(), 'a.flat');
    flat.save(file);
    const back = FlatIndex.load(file);
    assert.equal(back.size, 700);
    const q = vec(3, 0, 16);
    assert.deepEqual(back.search(q, 10), flat.search(q, 10));
    const bytes = fs.readFileSync(file);
    bytes[bytes.length - 1] ^= 1;
    fs.writeFileSync(file, bytes);
    assert.throws(() => FlatIndex.load(file), /checksum/);
  });
}

test('ivf: trains itself and finds a vector', () => {
  const ivf = new IvfIndex(8, 'cosine', { trainAt: 300, seed: 7 });
  for (let i = 0; i < 600; i++) ivf.add(i, vec(1, i, 8));
  assert.equal(ivf.size, 600);
  assert.ok(ivf.nlist > 0);
  assert.equal(ivf.search(vec(1, 5, 8), 3, null, ivf.nlist)[0].id, 5);
  assert.equal(ivf.delete(5), true);
  assert.ok(!ivf.search(vec(1, 5, 8), 3, null, ivf.nlist).some((h) => h.id === 5));
  ivf.retrain();
  ivf.compact();
  assert.equal(ivf.size, 599);
});

test('tier: seal, checkpoint, close, open', () => {
  const dir = path.join(tmp(), 'index');
  const tier = TieredIndex.create(8, 'dot', { 'graph.efSearch': '64' });
  for (let i = 0; i < 500; i++) tier.add(i, vec(1, i, 8));
  assert.equal(tier.sealNow(), true);
  assert.equal(tier.segmentCount, 1);
  assert.equal(tier.size, 500);
  assert.equal(tier.delete(3), true);
  const hits = tier.search(vec(1, 9, 8), 5);
  assert.equal(hits.length, 5);
  assert.ok(hits.every((h) => h.id !== 3));
  assert.equal(tier.search(vec(1, 9, 8), 5, 0, (id) => id < 100).length, 5);
  tier.checkpoint(dir);
  tier.close();
  assert.throws(() => tier.add(1, vec(1, 1, 8)), /closed/i);
  const reopened = TieredIndex.open(dir);
  assert.equal(reopened.size, 499);
  assert.throws(() => TieredIndex.open(dir), /lock|held|another/i);
  reopened.close();
  assert.throws(() => TieredIndex.create(8, 'l2', { nonsense: '1' }), /nonsense|unknown/i);
});

for (const name of ['sealed-fp32-l2', 'sealed-fp32-cosine', 'sealed-sq8-dot', 'multi-segment', 'hidden-deletes']) {
  test(`the golden directory of Java: ${name}`, () => {
    // Java wrote the answers in the scalar summation order, this build adds in the order of the CPU: ids equal, scores within 1e-5
    const lines = fs.readFileSync(path.join(CONFORMANCE, name, 'case.tsv'), 'utf8').split('\n').map((l) => l.split('\t'));
    const head = Object.fromEntries(lines.filter((l) => l.length === 2));
    const dim = Number(head.dim);
    const qseed = Number(head.qseed);
    const copy = path.join(tmp(), 'index');
    fs.cpSync(path.join(CONFORMANCE, name, 'index'), copy, { recursive: true });
    const tier = TieredIndex.open(copy);
    let checked = 0;
    for (const l of lines) {
      if (l[0] !== 'exact' || l[4] !== 'none') continue;
      const [k, ef, query, answer] = [Number(l[1]), Number(l[2]), Number(l[5]), l[6]];
      const want = answer.split(',').filter(Boolean).map((a) => {
        const [id, hex] = a.split(':');
        return { id: Number(id), score: Buffer.from(parseInt(hex, 16).toString(16).padStart(8, '0'), 'hex').readFloatBE(0) };
      });
      const got = tier.search(vec(qseed, query, dim), k, ef);
      assert.deepEqual(got.map((h) => h.id), want.map((h) => h.id), `${name} query ${query}`);
      got.forEach((h, i) => assert.ok(Math.abs(h.score - want[i].score) <= 1e-5 * Math.max(1, Math.abs(want[i].score))));
      checked++;
    }
    assert.ok(checked > 0);
    tier.close();
  });
}

test('ids must be whole safe numbers', () => {
  const flat = new FlatIndex(2);
  flat.add(1, [1, 0]);
  for (const bad of [1.5, NaN, Infinity, -Infinity, 2 ** 53, -(2 ** 60)]) {
    assert.throws(() => flat.add(bad, [0, 1]), /safe integer/, `add ${bad}`);
    assert.throws(() => flat.delete(bad), /safe integer/, `delete ${bad}`);
  }
  assert.equal(flat.size, 1);
  assert.equal(flat.delete(1.0), true);
  const ivf = new IvfIndex(2);
  assert.throws(() => ivf.add(0.5, [1, 0]), /safe integer/);
  const tier = TieredIndex.create(2);
  assert.throws(() => tier.add(NaN, [1, 0]), /safe integer/);
  assert.throws(() => tier.delete(2.5), /safe integer/);
  tier.close();
});

test('a file with an id beyond 2^53 is refused at load', () => {
  const dir = tmp();
  try {
    const file = path.join(dir, 'big.flat');
    const flat = new FlatIndex(2);
    flat.add(5, [1, 0]);
    flat.save(file);
    const bytes = fs.readFileSync(file);
    bytes.writeBigInt64BE((1n << 53n) + 1n, 37); // the first id follows the 37-byte header
    fs.writeFileSync(file, bytes);
    assert.throws(() => FlatIndex.load(file), /not a safe integer/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

// A hang would block this process, so each case runs in a child with a timeout.
test('a filter cannot call into its own index', () => {
  const { spawnSync } = require('node:child_process');
  const script = `
    const { FlatIndex, IvfIndex, TieredIndex } = require(${JSON.stringify(path.resolve(__dirname, '..'))});
    const made = [new FlatIndex(2), new IvfIndex(2, 'l2', { trainAt: 1000000 }), TieredIndex.create(2)];
    for (const idx of made) {
      idx.add(1, [0, 1]);
      idx.add(2, [1, 0]);
      const calls = [(id) => idx.delete(id), (id) => idx.add(9, [0, 0]), () => idx.size, () => idx.search([0, 0], 1), ...(idx.compact ? [() => idx.compact()] : []), ...(idx.close ? [() => idx.close()] : [])];
      for (const call of calls) {
        let msg = '';
        const f = (id) => { call(id); return true; }; try { if (idx.sealNow) idx.search([0, 0], 1, 0, f); else idx.search([0, 0], 1, f); } catch (e) { msg = String(e.message); }
        if (!/inside a filter callback/.test(msg)) { console.log('FAIL ' + msg); process.exit(1); }
      }
      if (idx.size !== 2) { console.log('FAIL size'); process.exit(1); }
    }
    console.log('ok');
  `;
  const r = spawnSync(process.execPath, ['-e', script], { timeout: 20000, encoding: 'utf8' });
  assert.equal(r.error, undefined, 'the child did not finish: ' + (r.error && r.error.message));
  assert.equal(r.stdout.trim(), 'ok', r.stdout + r.stderr);
});

test('tier: health, waits, maintain and metrics', async () => {
  const tier = TieredIndex.create(8, 'dot');
  assert.equal(tier.health(), 'ok');
  assert.equal(tier.lastError(), null);
  for (let i = 0; i < 300; i++) tier.add(i, vec(1, i, 8));
  assert.equal(tier.sealNow(), true);
  tier.maintain();
  assert.equal(await tier.awaitIdle(30000), true);
  assert.equal(await tier.awaitCapacity(30000), true);
  const m = tier.metrics();
  assert.equal(m['tiervec.adds'], 300);
  assert.equal(m['tiervec.seals'], 1);
  assert.ok(Object.values(m).every((v) => typeof v === 'number'));
  assert.throws(() => tier.awaitIdle(-1), /timeout/);
  tier.close();
  assert.equal(await tier.awaitIdle(100), true); // a closed tier with nothing due is idle, as in Java
  assert.throws(() => tier.add(1, vec(1, 1, 8)));
});

const SEAL_CFG = { tailLimit: '40', smallLimit: '0', tailAgeMs: '0' };

test('tier: the worker seals a full tail without sealNow', async () => {
  const tier = TieredIndex.create(8, 'dot', SEAL_CFG);
  for (let i = 0; i < 40; i++) tier.add(i, vec(1, i, 8));
  tier.maintain();
  assert.equal(await tier.awaitIdle(30000), true);
  assert.ok(tier.metrics()['tiervec.seals'] >= 1);
  assert.equal(tier.health(), 'ok');
  tier.close();
  assert.notEqual(tier.health(), 'failed'); // a worker stopped by close is not a failure
});

test('tier: close stops a running merge and then frees the directory', async () => {
  const dir = path.join(tmp(), 'index');
  // at 100 rows a second, the merge of the 4,000 rows takes about 40 seconds
  const tier = TieredIndex.create(8, 'dot', { maxSegments: '1', mergeRatePerSec: '100', tailAgeMs: '0', tailLimit: '100000' });
  for (let i = 0; i < 2000; i++) tier.add(i, vec(1, i, 8));
  assert.equal(tier.sealNow(), true);
  tier.checkpoint(dir);
  for (let i = 2000; i < 4000; i++) tier.add(i, vec(1, i, 8));
  assert.equal(tier.sealNow(), true);
  await new Promise((done) => setTimeout(done, 1000)); // the worker has started the merge
  assert.equal(await tier.awaitIdle(50), false); // the merge is due or runs
  assert.equal(tier.metrics()['tiervec.merges'], 0);
  assert.throws(() => TieredIndex.open(dir), /lock|held|another/i);
  const start = Date.now();
  tier.close();
  assert.ok(Date.now() - start < 10000, `close took ${Date.now() - start} ms`);
  const again = TieredIndex.open(dir);
  assert.equal(again.size, 2000);
  again.close();
});

test('tier: an opened tier has a worker too', async () => {
  const dir = path.join(tmp(), 'index');
  const first = TieredIndex.create(8, 'dot', SEAL_CFG);
  for (let i = 0; i < 10; i++) first.add(i, vec(1, i, 8));
  first.sealNow();
  first.checkpoint(dir);
  first.close();
  const tier = TieredIndex.open(dir, SEAL_CFG);
  for (let i = 100; i < 140; i++) tier.add(i, vec(1, i, 8));
  tier.maintain();
  assert.equal(await tier.awaitIdle(30000), true);
  assert.ok(tier.metrics()['tiervec.seals'] >= 1);
  assert.equal(tier.health(), 'ok');
  tier.close();
  assert.notEqual(tier.health(), 'failed');
});
