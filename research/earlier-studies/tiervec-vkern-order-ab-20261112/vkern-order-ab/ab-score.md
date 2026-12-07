# ab.py score: tiervec fixed-order lane sum (PR 105), study tiervec-vkern-order-ab-20261112

Ratio compared arm / A, < 1 = the compared arm is faster (every figure is lower-is-better; recall rows are controls). B = head of PR 105 (fixed-order sum), Z = A again (A/A control). One machine (the cores are in arms.txt), ABBA over blocks of rounds, round 0 dropped by ab.py, ab.py --noise.

**STATUS: WEAK**


## j25 micro

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| dot768 | gating | 22 | 161.3 | 61.23 | -100 (-62.03%) | 0.380 [0.375, 0.392] | disjoint | 1.000 [1.000, 1.000] (22) | 1.44e-08 | FASTER by 60.8 to 62.5 percent |
| l2768 | gating | 22 | 58.84 | 70.51 | +11.67 (+19.84%) | 1.196 [1.180, 1.219] | disjoint | 1.002 [0.997, 1.011] (22) | 1.44e-08 | SLOWER by 18.0 to 21.9 percent |
| dotq8768 | gating | 22 | 99.31 | 118.3 | +19.02 (+19.15%) | 1.196 [1.190, 1.197] | disjoint | 1.000 [0.995, 1.001] (22) | 1.44e-08 | SLOWER by 19.0 to 19.7 percent |
| dot128 | info | 22 | 28.37 | 14.67 | -13.71 (-48.31%) | 0.514 [0.502, 0.519] | disjoint | 1.000 [0.988, 1.012] (22) | 1.44e-08 | FASTER by 48.1 to 49.8 percent |
| l2128 | info | 22 | 11.38 | 16.57 | +5.196 (+45.67%) | 1.440 [1.387, 1.479] | overlap | 0.990 [0.914, 1.006] (22) | 1.37e-07 | NOT RESOLVED (interval [1.387, 1.479] is not inside the band and no change is claimed) |
| dotq8128 | info | 22 | 14.66 | 35.73 | +21.07 (+143.74%) | 2.441 [2.411, 2.460] | disjoint | 1.000 [0.988, 1.010] (22) | 1.44e-08 | SLOWER by 141.1 to 146.0 percent |

## j25 bench

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| p50_ef100 | gating | 22 | 80 | 95 | +15 (+18.75%) | 1.180 [1.163, 1.190] | disjoint | 0.994 [0.988, 1.006] (22) | 1.18e-08 | SLOWER by 16.3 to 19.0 percent |
| recall_ef20 | control | 22 | 0.9617 | 0.9617 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef50 | control | 22 | 0.993 | 0.993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef100 | control | 22 | 0.9973 | 0.9973 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef200 | control | 22 | 0.9993 | 0.9993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef400 | control | 22 | 1 | 1 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef50 | control | 22 | 0.993 | 0.993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef100 | control | 22 | 0.9973 | 0.9973 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef200 | control | 22 | 0.9993 | 0.9993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| build_s | info | 22 | 4.7 | 5.9 | +1.2 (+25.53%) | 1.255 [1.255, 1.277] | disjoint | 1.000 [0.979, 1.000] (22) | 5.54e-09 | SLOWER by 25.5 to 27.7 percent |
| p50_ef20 | info | 22 | 25 | 30 | +5 (+20.00%) | 1.180 [1.157, 1.200] | overlap | 1.000 [1.000, 1.000] (22) | 1.15e-07 | NOT RESOLVED (interval [1.157, 1.200] is not inside the band and no change is claimed) |
| p50_ef50 | info | 22 | 47 | 57 | +10 (+21.28%) | 1.234 [1.163, 1.239] | overlap | 1.000 [0.948, 1.011] (22) | 1.97e-07 | NOT RESOLVED (interval [1.163, 1.239] is not inside the band and no change is claimed) |
| p50_ef200 | info | 22 | 165 | 193 | +28 (+16.97%) | 1.170 [1.159, 1.184] | disjoint | 0.988 [0.988, 0.997] (22) | 1.29e-08 | A/A SEPARATED: no claim |
| p50_ef400 | info | 22 | 369.5 | 428.5 | +59 (+15.97%) | 1.161 [1.152, 1.167] | disjoint | 0.997 [0.989, 1.011] (22) | 1.36e-08 | SLOWER by 15.2 to 16.7 percent |
| p99_ef20 | info | 22 | 41.5 | 50 | +8.5 (+20.48%) | 1.172 [1.114, 1.238] | overlap | 0.977 [0.955, 1.022] (22) | 4.3e-07 | NOT RESOLVED (interval [1.114, 1.238] is not inside the band and no change is claimed) |
| p99_ef50 | info | 22 | 74 | 82.5 | +8.5 (+11.49%) | 1.111 [1.074, 1.153] | overlap | 0.967 [0.934, 1.000] (22) | 8.23e-06 | NOT RESOLVED (interval [1.074, 1.153] is not inside the band and no change is claimed) |
| p99_ef100 | info | 22 | 110.5 | 131 | +20.5 (+18.55%) | 1.186 [1.163, 1.198] | disjoint | 0.986 [0.972, 1.035] (22) | 1.37e-08 | SLOWER by 16.3 to 19.8 percent |
| p99_ef200 | info | 22 | 211.5 | 245.5 | +34 (+16.08%) | 1.166 [1.135, 1.206] | disjoint | 0.988 [0.969, 1.010] (22) | 1.4e-08 | SLOWER by 13.5 to 20.6 percent |
| p99_ef400 | info | 22 | 418 | 484.5 | +66.5 (+15.91%) | 1.159 [1.135, 1.180] | disjoint | 0.992 [0.972, 1.013] (22) | 1.4e-08 | SLOWER by 13.5 to 18.0 percent |
| sp50_ef50 | info | 22 | 48 | 55 | +7 (+14.58%) | 1.125 [1.125, 1.143] | disjoint | 1.000 [0.990, 1.021] (22) | 9.51e-09 | SLOWER by 12.5 to 14.3 percent |
| sp50_ef100 | info | 22 | 91 | 102 | +11 (+12.09%) | 1.126 [1.110, 1.133] | overlap | 0.995 [0.978, 1.000] (22) | 1.47e-08 | NOT RESOLVED (interval [1.110, 1.133] is not inside the band and no change is claimed) |
| sp50_ef200 | info | 22 | 133 | 163 | +30 (+22.56%) | 1.224 [1.218, 1.241] | overlap | 1.000 [0.992, 1.015] (22) | 1.97e-07 | NOT RESOLVED (interval [1.218, 1.241] is not inside the band and no change is claimed) |
| sp99_ef50 | info | 22 | 68 | 77.5 | +9.5 (+13.97%) | 1.117 [1.097, 1.153] | overlap | 1.000 [0.978, 1.015] (22) | 4.37e-08 | NOT RESOLVED (interval [1.097, 1.153] is not inside the band and no change is claimed) |
| sp99_ef100 | info | 22 | 153.5 | 169.5 | +16 (+10.42%) | 1.102 [1.090, 1.142] | overlap | 0.987 [0.974, 1.020] (22) | 6.1e-07 | NOT RESOLVED (interval [1.090, 1.142] is not inside the band and no change is claimed) |
| sp99_ef200 | info | 22 | 172 | 212 | +40 (+23.26%) | 1.233 [1.188, 1.260] | overlap | 1.009 [0.988, 1.036] (22) | 2.6e-06 | NOT RESOLVED (interval [1.188, 1.260] is not inside the band and no change is claimed) |

## j21 micro

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| dot768 | gating | 22 | 58.45 | 165.8 | +107.4 (+183.72%) | 2.848 [2.785, 2.990] | disjoint | 1.006 [0.997, 1.041] (22) | 1.44e-08 | SLOWER by 178.5 to 199.0 percent |
| l2768 | gating | 22 | 159.2 | 168.7 | +9.434 (+5.92%) | 1.061 [1.058, 1.081] | overlap | 1.002 [0.979, 1.011] (22) | 3.74e-07 | NOT RESOLVED (interval [1.058, 1.081] is not inside the band and no change is claimed) |
| dotq8768 | gating | 22 | 100.1 | 336.1 | +235.9 (+235.58%) | 3.354 [3.293, 3.365] | disjoint | 1.000 [0.998, 1.006] (22) | 1.44e-08 | SLOWER by 229.3 to 236.5 percent |
| dot128 | info | 22 | 10.26 | 28.76 | +18.5 (+180.39%) | 2.926 [2.646, 3.099] | disjoint | 0.989 [0.919, 1.020] (22) | 1.44e-08 | SLOWER by 164.6 to 209.9 percent |
| l2128 | info | 22 | 29.58 | 37.81 | +8.23 (+27.82%) | 1.268 [1.249, 1.279] | disjoint | 0.996 [0.984, 1.000] (22) | 1.44e-08 | SLOWER by 24.9 to 27.9 percent |
| dotq8128 | info | 22 | 14.62 | 63.46 | +48.84 (+334.00%) | 4.298 [4.243, 4.338] | disjoint | 0.998 [0.981, 1.005] (22) | 1.44e-08 | SLOWER by 324.3 to 333.8 percent |

## j21 bench

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| p50_ef100 | gating | 22 | 79 | 94 | +15 (+18.99%) | 1.204 [1.177, 1.221] | disjoint | 1.006 [0.981, 1.032] (22) | 1.08e-08 | SLOWER by 17.7 to 22.1 percent |
| recall_ef20 | control | 22 | 0.9617 | 0.9617 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef50 | control | 22 | 0.993 | 0.993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef100 | control | 22 | 0.9973 | 0.9973 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef200 | control | 22 | 0.9993 | 0.9993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| recall_ef400 | control | 22 | 1 | 1 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef50 | control | 22 | 0.993 | 0.993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef100 | control | 22 | 0.9973 | 0.9973 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| srecall_ef200 | control | 22 | 0.9993 | 0.9993 | +0 (+0.00%) | 1.000 [1.000, 1.000] | overlap | 1.000 [1.000, 1.000] (22) | 1 | CONTROL ok |
| build_s | info | 22 | 4.8 | 6 | +1.2 (+25.00%) | 1.250 [1.224, 1.271] | disjoint | 1.000 [0.990, 1.010] (22) | 6.92e-09 | SLOWER by 22.4 to 27.1 percent |
| p50_ef20 | info | 22 | 25 | 29 | +4 (+16.00%) | 1.183 [1.160, 1.208] | disjoint | 1.000 [1.000, 1.042] (22) | 6.84e-09 | SLOWER by 16.0 to 20.8 percent |
| p50_ef50 | info | 22 | 47 | 57 | +10 (+21.28%) | 1.223 [1.202, 1.247] | disjoint | 1.000 [0.978, 1.043] (22) | 1.13e-08 | SLOWER by 20.2 to 24.7 percent |
| p50_ef200 | info | 22 | 163 | 193 | +30 (+18.40%) | 1.179 [1.149, 1.208] | disjoint | 0.991 [0.975, 1.012] (22) | 1.36e-08 | SLOWER by 14.9 to 20.8 percent |
| p50_ef400 | info | 22 | 374.5 | 433 | +58.5 (+15.62%) | 1.156 [1.144, 1.173] | disjoint | 1.003 [0.987, 1.016] (22) | 1.37e-08 | SLOWER by 14.4 to 17.3 percent |
| p99_ef20 | info | 22 | 42 | 49 | +7 (+16.67%) | 1.167 [1.143, 1.195] | overlap | 1.000 [0.955, 1.100] (22) | 1.45e-07 | NOT RESOLVED (interval [1.143, 1.195] is not inside the band and no change is claimed) |
| p99_ef50 | info | 22 | 68 | 82 | +14 (+20.59%) | 1.181 [1.169, 1.224] | overlap | 0.986 [0.943, 1.015] (22) | 1.77e-08 | NOT RESOLVED (interval [1.169, 1.224] is not inside the band and no change is claimed) |
| p99_ef100 | info | 22 | 108.5 | 129.5 | +21 (+19.35%) | 1.197 [1.174, 1.220] | disjoint | 1.009 [0.963, 1.019] (22) | 1.32e-08 | SLOWER by 17.4 to 22.0 percent |
| p99_ef200 | info | 22 | 209 | 243 | +34 (+16.27%) | 1.166 [1.116, 1.210] | overlap | 0.981 [0.946, 1.019] (22) | 4.46e-07 | NOT RESOLVED (interval [1.116, 1.210] is not inside the band and no change is claimed) |
| p99_ef400 | info | 22 | 420.5 | 491 | +70.5 (+16.77%) | 1.174 [1.144, 1.218] | overlap | 1.007 [0.981, 1.057] (22) | 3.46e-07 | NOT RESOLVED (interval [1.144, 1.218] is not inside the band and no change is claimed) |
| sp50_ef50 | info | 22 | 48 | 55 | +7 (+14.58%) | 1.146 [1.146, 1.158] | disjoint | 1.000 [0.979, 1.010] (22) | 7.44e-09 | SLOWER by 14.6 to 15.8 percent |
| sp50_ef100 | info | 22 | 91 | 103 | +12 (+13.19%) | 1.133 [1.120, 1.148] | overlap | 0.989 [0.968, 1.000] (22) | 1.73e-08 | NOT RESOLVED (interval [1.120, 1.148] is not inside the band and no change is claimed) |
| sp50_ef200 | info | 22 | 134.5 | 165 | +30.5 (+22.68%) | 1.228 [1.215, 1.238] | disjoint | 1.007 [0.993, 1.015] (22) | 1.22e-08 | SLOWER by 21.5 to 23.8 percent |
| sp99_ef50 | info | 22 | 68 | 77 | +9 (+13.24%) | 1.146 [1.124, 1.163] | overlap | 1.000 [0.977, 1.007] (22) | 1.54e-08 | NOT RESOLVED (interval [1.124, 1.163] is not inside the band and no change is claimed) |
| sp99_ef100 | info | 22 | 153.5 | 170.5 | +17 (+11.07%) | 1.103 [1.075, 1.134] | overlap | 0.993 [0.958, 1.019] (22) | 3.83e-07 | NOT RESOLVED (interval [1.075, 1.134] is not inside the band and no change is claimed) |
| sp99_ef200 | info | 22 | 173 | 213.5 | +40.5 (+23.41%) | 1.236 [1.207, 1.249] | overlap | 1.003 [0.988, 1.029] (22) | 1.69e-07 | NOT RESOLVED (interval [1.207, 1.249] is not inside the band and no change is claimed) |

## j25 bits (micro BITS lines)

A: 138 of 276 cell-runs changed bits between the first call and later calls; Z: 138 of 276; B: 0 of 276. First call of A against B: 6 of 12 cells differ (the data tells the two orders apart).

## j21 bits (micro BITS lines)

A: 0 of 276 cell-runs changed bits between the first call and later calls; Z: 0 of 276; B: 0 of 276. First call of A against B: 6 of 12 cells differ (the data tells the two orders apart).

## Validity

- WEAK: j21 micro dot768: the B/A interval [2.785, 2.990] is wider than 0.04
- WEAK: j21 micro dotq8768: the B/A interval [3.293, 3.365] is wider than 0.04

## Generated statement (gating figures; one machine, laptop pair 6,7; claims only as the README allows)

- j25 micro dot768: FASTER by 60.8 to 62.5 percent; B/A 0.380 [0.375, 0.392], B-A -100 (-62.03%), 22 clean pairs, ranges disjoint
- j25 micro l2768: SLOWER by 18.0 to 21.9 percent; B/A 1.196 [1.180, 1.219], B-A +11.7 (+19.84%), 22 clean pairs, ranges disjoint
- j25 micro dotq8768: SLOWER by 19.0 to 19.7 percent; B/A 1.196 [1.190, 1.197], B-A +19 (+19.15%), 22 clean pairs, ranges disjoint
- j25 bench p50_ef100: SLOWER by 16.3 to 19.0 percent; B/A 1.180 [1.163, 1.190], B-A +15 (+18.75%), 22 clean pairs, ranges disjoint
- j21 micro dot768: SLOWER by 178.5 to 199.0 percent; B/A 2.848 [2.785, 2.990], B-A +107 (+183.72%), 22 clean pairs, ranges disjoint
- j21 micro l2768: NOT RESOLVED (interval [1.058, 1.081] is not inside the band and no change is claimed); B/A 1.061 [1.058, 1.081], B-A +9.43 (+5.92%), 22 clean pairs, ranges overlap
- j21 micro dotq8768: SLOWER by 229.3 to 236.5 percent; B/A 3.354 [3.293, 3.365], B-A +236 (+235.58%), 22 clean pairs, ranges disjoint
- j21 bench p50_ef100: SLOWER by 17.7 to 22.1 percent; B/A 1.204 [1.177, 1.221], B-A +15 (+18.99%), 22 clean pairs, ranges disjoint
- no-harm margin (DECISIONS #240 point 7, 3 percent): HARM: 7 gating figure(s) with a lower end above 1.03; every gating upper end at or below 1.03: no; largest gating upper end 3.365
