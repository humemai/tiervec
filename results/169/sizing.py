import glob, os, re, sys, math, random, statistics as st
root = sys.argv[1]
V = {}
for f in glob.glob(os.path.join(root, '*.txt')):
    fam, wl, arm, rnd, _ = os.path.basename(f).split('.')
    if int(rnd) == 0:
        continue
    for line in open(f):
        m = re.match(r'MICRO kernel=(\w+) n=(\d+) ns_med=([\d.]+)', line)
        if m:
            V.setdefault((fam, m.group(1) + m.group(2)), {}).setdefault(arm, []).append(float(m.group(3)))
        m = re.match(r'\s*BENCH n=20000 ef=100\s+recall@10=[\d.]+ p50=(\d+) us', line)
        if m:
            V.setdefault((fam, 'search'), {}).setdefault(arm, []).append(float(m.group(1)))
random.seed(11)
def ci(xs, B):
    n = len(xs)
    bs = sorted(st.fmean(random.choices(xs, k=n)) for _ in range(B))
    return bs[int(0.025 * B)], bs[int(0.975 * B) - 1]
SIM = 1000
for N in (20, 24):
    print('== N=%d, K=5 kernel, K=2 search, %d simulated studies; true ratio 1 or shifted by the margin' % (N, SIM))
    worst_any = 0
    aa_fail = {}
    for key in sorted(V):
        K = 2 if key[1] == 'search' else 5
        a = [math.log(x) for x in V[key]['A'] + V[key]['Z']]
        b = [math.log(x) for x in V[key]['B']]
        w, bad, bad_any, bad_straddle = [], 0, 0, 0
        mb = st.fmean(b); ma = st.fmean(a)
        for _ in range(SIM):
            ratio, ratz = [], []
            for r in range(N):
                am = st.fmean(random.choices(a, k=K)); bm = st.fmean(random.choices(b, k=K)) - mb + ma + math.log(1.03); zm = st.fmean(random.choices(a, k=K))
                ratio.append(bm - am); ratz.append(zm - am)
            lo, hi = ci(ratio, 300)
            w.append(math.exp(hi - lo))
            if abs(math.exp(st.fmean(ratz)) - 1) > 0.03 or math.exp(st.fmean(ratz)) < 0.97: bad += 1
            if w[-1] > 1.15: bad_any += 1
            if w[-1] > 1.05: bad_straddle += 1
        w.sort()
        print('  %-16s hi/lo median %.4f p99 %.4f | share A/A outside [0.97,1.03] %.3f | share hi/lo>1.15 %.3f, >1.05 %.3f' % (key[0] + ' ' + key[1], w[SIM // 2], w[int(SIM * .99)], bad / SIM, bad_any / SIM, bad_straddle / SIM))
