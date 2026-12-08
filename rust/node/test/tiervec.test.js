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
