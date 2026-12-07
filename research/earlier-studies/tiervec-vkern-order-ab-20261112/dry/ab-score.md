# ab.py score: tiervec fixed-order lane sum (PR 105), study tiervec-vkern-order-ab-20261112

Ratio compared arm / A, < 1 = the compared arm is faster (every figure is lower-is-better; recall rows are controls). B = head of PR 105 (fixed-order sum), Z = A again (A/A control). One machine (the cores are in arms.txt), ABBA over blocks of rounds, round 0 dropped by ab.py, ab.py --noise.

**STATUS: WEAK**


## j25 micro

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| dot768 | gating | 1 | 170 | 180.3 | +10.35 (+6.09%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| l2768 | gating | 1 | 156.6 | 169.5 | +12.84 (+8.20%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dotq8768 | gating | 1 | 104.8 | 112.8 | +8.043 (+7.68%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dot128 | info | 1 | 28.94 | 32.39 | +3.453 (+11.93%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| l2128 | info | 1 | 26.24 | 32.41 | +6.172 (+23.52%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dotq8128 | info | 1 | 15 | 22.25 | +7.249 (+48.33%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |

## j25 bench

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| p50_ef100 | gating | 1 | 132 | 154 | +22 (+16.67%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef20 | control | 1 | 0.9617 | 0.9617 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef50 | control | 1 | 0.993 | 0.993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef100 | control | 1 | 0.9973 | 0.9973 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef200 | control | 1 | 0.9993 | 0.9993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef400 | control | 1 | 1 | 1 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef50 | control | 1 | 0.993 | 0.993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef100 | control | 1 | 0.9973 | 0.9973 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef200 | control | 1 | 0.9993 | 0.9993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| build_s | info | 1 | 6.9 | 8.1 | +1.2 (+17.39%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef20 | info | 1 | 52 | 53 | +1 (+1.92%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef50 | info | 1 | 106 | 105 | -1 (-0.94%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef200 | info | 1 | 304 | 333 | +29 (+9.54%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef400 | info | 1 | 633 | 936 | +303 (+47.87%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef20 | info | 1 | 116 | 121 | +5 (+4.31%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef50 | info | 1 | 193 | 212 | +19 (+9.84%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef100 | info | 1 | 246 | 302 | +56 (+22.76%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef200 | info | 1 | 562 | 645 | +83 (+14.77%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef400 | info | 1 | 1045 | 1260 | +215 (+20.57%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef50 | info | 1 | 84 | 93 | +9 (+10.71%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef100 | info | 1 | 150 | 197 | +47 (+31.33%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef200 | info | 1 | 209 | 289 | +80 (+38.28%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef50 | info | 1 | 141 | 201 | +60 (+42.55%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef100 | info | 1 | 305 | 366 | +61 (+20.00%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef200 | info | 1 | 375 | 626 | +251 (+66.93%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |

## j21 micro

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| dot768 | gating | 1 | 60.22 | 178.9 | +118.7 (+197.05%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| l2768 | gating | 1 | 164.8 | 173.5 | +8.726 (+5.30%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dotq8768 | gating | 1 | 105.3 | 363.8 | +258.4 (+245.35%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dot128 | info | 1 | 11.4 | 38.04 | +26.65 (+233.86%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| l2128 | info | 1 | 30.27 | 38.03 | +7.765 (+25.66%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| dotq8128 | info | 1 | 15.82 | 62.47 | +46.66 (+295.00%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |

## j21 bench

| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |
|---|---|---|---|---|---|---|---|---|---|---|
| p50_ef100 | gating | 1 | 139 | 151 | +12 (+8.63%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef20 | control | 1 | 0.9617 | 0.9617 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef50 | control | 1 | 0.993 | 0.993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef100 | control | 1 | 0.9973 | 0.9973 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef200 | control | 1 | 0.9993 | 0.9993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| recall_ef400 | control | 1 | 1 | 1 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef50 | control | 1 | 0.993 | 0.993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef100 | control | 1 | 0.9973 | 0.9973 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| srecall_ef200 | control | 1 | 0.9993 | 0.9993 | +0 (+0.00%) | nan [nan, nan] | overlap | n/a | nan | WEAK (fewer than 10 clean pairs) |
| build_s | info | 1 | 7.3 | 8.6 | +1.3 (+17.81%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef20 | info | 1 | 49 | 55 | +6 (+12.24%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef50 | info | 1 | 92 | 100 | +8 (+8.70%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef200 | info | 1 | 289 | 316 | +27 (+9.34%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p50_ef400 | info | 1 | 678 | 876 | +198 (+29.20%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef20 | info | 1 | 125 | 123 | -2 (-1.60%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef50 | info | 1 | 181 | 212 | +31 (+17.13%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef100 | info | 1 | 264 | 302 | +38 (+14.39%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef200 | info | 1 | 482 | 536 | +54 (+11.20%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| p99_ef400 | info | 1 | 1093 | 1347 | +254 (+23.24%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef50 | info | 1 | 104 | 94 | -10 (-9.62%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef100 | info | 1 | 128 | 172 | +44 (+34.38%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp50_ef200 | info | 1 | 279 | 260 | -19 (-6.81%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef50 | info | 1 | 183 | 192 | +9 (+4.92%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef100 | info | 1 | 234 | 365 | +131 (+55.98%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |
| sp99_ef200 | info | 1 | 390 | 538 | +148 (+37.95%) | nan [nan, nan] | disjoint | n/a | nan | WEAK (fewer than 10 clean pairs) |

## j25 bits (micro BITS lines)

A: 12 of 24 cell-runs changed bits between the first call and later calls; Z: 12 of 24; B: 0 of 24. First call of A against B: 6 of 12 cells differ (the data tells the two orders apart).

## j21 bits (micro BITS lines)

A: 0 of 24 cell-runs changed bits between the first call and later calls; Z: 0 of 24; B: 0 of 24. First call of A against B: 6 of 12 cells differ (the data tells the two orders apart).

## Validity

- WEAK: j25 micro dot768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j25 micro l2768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j25 micro dotq8768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j25 bench p50_ef100: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j21 micro dot768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j21 micro l2768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j21 micro dotq8768: 1 clean pairs on B/A, 1 on Z/A (need 10)
- WEAK: j21 bench p50_ef100: 1 clean pairs on B/A, 1 on Z/A (need 10)

## Generated statement (gating figures; one machine, laptop pair 6,7; claims only as the README allows)

- j25 micro dot768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +10.3 (+6.09%), 1 clean pairs, ranges disjoint
- j25 micro l2768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +12.8 (+8.20%), 1 clean pairs, ranges disjoint
- j25 micro dotq8768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +8.04 (+7.68%), 1 clean pairs, ranges disjoint
- j25 bench p50_ef100: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +22 (+16.67%), 1 clean pairs, ranges disjoint
- j21 micro dot768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +119 (+197.05%), 1 clean pairs, ranges disjoint
- j21 micro l2768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +8.73 (+5.30%), 1 clean pairs, ranges disjoint
- j21 micro dotq8768: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +258 (+245.35%), 1 clean pairs, ranges disjoint
- j21 bench p50_ef100: WEAK (fewer than 10 clean pairs); B/A nan [nan, nan], B-A +12 (+8.63%), 1 clean pairs, ranges disjoint
