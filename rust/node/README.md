# tiervec (Node.js)

Node.js binding of the Rust build of [tiervec](https://github.com/humemai/tiervec), made with napi-rs: a flat index, an IVF index, and a tiered index (a flat tail, graph segments, seal, merge, checkpoint). A directory that the last Java build (branch `java-final`) wrote opens here. Pre-release, `private` in `package.json`: nothing is published.

```js
const { FlatIndex, TieredIndex } = require('tiervec');

const flat = new FlatIndex(3, 'l2');
flat.add(7, new Float32Array([1, 0, 0]));
flat.search(new Float32Array([1, 0.1, 0]), 1); // [{ id: 7, score: -0.01... }]

async function main() {
  const tier = TieredIndex.create(3, 'cosine');
  tier.add(1, [0, 1, 0]);
  tier.sealNow();
  tier.checkpoint('index-dir');
  await tier.awaitIdle(30000); // a promise: true when no seal or merge is due; the wait is on the thread pool
  tier.health(); // 'ok', 'degraded' or 'failed'; also lastError(), awaitCapacity(timeoutMs), maintain()
  tier.metrics()['tiervec.seals']; // an object of the counters and gauges by their Java names
  tier.close();
}
main();
```

A score is higher for a better match under every metric (`'cosine'`, `'dot'`, `'l2'`; the score of L2 is the negative squared distance). A vector is a `Float32Array` or an array of numbers. An id is a JavaScript number and must be a safe integer. A filter is a function `(id) => boolean`. Calls run on the calling thread, except `awaitIdle` and `awaitCapacity`, which wait on the thread pool. A tiered index runs its seals and merges on a worker thread of its own, started by `create` and `open` and stopped by `close`. `close` stops a seal or merge that is running instead of waiting for it to finish. Build and test: `npm ci && npm run build && npm test` in `rust/node`; `index.js` and `index.d.ts` are written by the build.
