# tvnight-20261129: many small collections (tiervec#165)

Rules: PREREG.md. A cell that is 'not read' reports no figure.

## Reopen: one tier, checkpoint, close, open, first search (milliseconds)

- R=20: 3 clean runs, spread 1.06, 4 files, 70356 bytes per tier. Cold open and first search p50 1.233 ms, p99 1.924 ms: reopen CHEAP (bar 10 ms and 50 ms). Unload by checkpoint and close: TOO SLOW (bar 20 ms).
- R=200: 3 clean runs, spread 1.06, 4 files, 353220 bytes per tier. Cold open and first search p50 2.111 ms, p99 3.193 ms: reopen CHEAP (bar 10 ms and 50 ms). Unload by checkpoint and close: TOO SLOW (bar 20 ms).
- R=2000: 3 clean runs, spread 1.03, 4 files, 3291280 bytes per tier. Cold open and first search p50 6.577 ms, p99 16.173 ms: reopen CHEAP (bar 10 ms and 50 ms). Unload by checkpoint and close: TOO SLOW (bar 20 ms).

| rows | step | p50 | p99 |
| --- | --- | --- | --- |
| 20 | coldOpen | 1.200 | 1.881 |
| 20 | coldFirstSearch | 0.028 | 0.071 |
| 20 | coldOpenAndFirstSearch | 1.233 | 1.924 |
| 20 | secondSearch | 0.016 | 0.028 |
| 20 | checkpointNewDirectory | 32.353 | 40.556 |
| 20 | checkpointAfterOneAdd | 26.620 | 30.899 |
| 20 | checkpointUnchanged | 26.104 | 31.269 |
| 20 | closeAfterCheckpoint | 0.027 | 0.063 |
| 20 | warmOpen | 0.546 | 0.764 |
| 20 | warmFirstSearch | 0.036 | 0.123 |
| 20 | warmOpenAndFirstSearch | 0.585 | 0.812 |
| 20 | closeWithoutCheckpoint | 0.012 | 0.030 |
| 200 | coldOpen | 1.966 | 3.011 |
| 200 | coldFirstSearch | 0.140 | 0.201 |
| 200 | coldOpenAndFirstSearch | 2.111 | 3.193 |
| 200 | secondSearch | 0.122 | 0.157 |
| 200 | checkpointNewDirectory | 32.872 | 41.509 |
| 200 | checkpointAfterOneAdd | 26.592 | 32.218 |
| 200 | checkpointUnchanged | 26.577 | 31.955 |
| 200 | closeAfterCheckpoint | 0.027 | 0.054 |
| 200 | warmOpen | 0.768 | 1.003 |
| 200 | warmFirstSearch | 0.141 | 0.229 |
| 200 | warmOpenAndFirstSearch | 0.911 | 1.262 |
| 200 | closeWithoutCheckpoint | 0.015 | 0.030 |
| 2000 | coldOpen | 6.279 | 15.791 |
| 2000 | coldFirstSearch | 0.288 | 0.399 |
| 2000 | coldOpenAndFirstSearch | 6.577 | 16.173 |
| 2000 | secondSearch | 0.235 | 0.326 |
| 2000 | checkpointNewDirectory | 37.141 | 53.224 |
| 2000 | checkpointAfterOneAdd | 26.553 | 32.239 |
| 2000 | checkpointUnchanged | 26.246 | 31.890 |
| 2000 | closeAfterCheckpoint | 0.024 | 0.077 |
| 2000 | warmOpen | 3.045 | 9.019 |
| 2000 | warmFirstSearch | 0.299 | 0.447 |
| 2000 | warmOpenAndFirstSearch | 3.331 | 9.317 |
| 2000 | closeWithoutCheckpoint | 0.019 | 0.040 |

## Search: one tier per collection against one shared tier with a filter (microseconds)

- n1000r200: PER-TIER (recall per 1.0000, shared 1.0000; p50 per/shared 0.014; heap per/shared 1.330)
- n1000r2000: PER-TIER (recall per 1.0000, shared 0.9920; p50 per/shared 0.034; heap per/shared 1.016)
- n10000r200: PER-TIER (recall per 1.0000, shared 1.0000; p50 per/shared 0.001; heap per/shared 1.340)
- n10000r20: TRADE-OFF (recall per 1.0000, shared 1.0000; p50 per/shared 0.009; heap per/shared 4.533)
- skew: not read (p50 max/min over clean rounds above 1.15: shared sized 2.28)
- n100r200: PER-TIER (recall per 1.0000, shared 1.0000; p50 per/shared 0.043; heap per/shared 1.287)
- n100r2000: PER-TIER (recall per 1.0000, shared 0.9998; p50 per/shared 0.289; heap per/shared 1.335)
- n1000r20: not read (p50 max/min over clean rounds above 1.15: shared sized 1.39)
- n100r20: not read (p50 max/min over clean rounds above 1.15: per 1.18)

Layout decision: the documentation recommends one tier per collection.

| cell | arm | clean rounds | p50 | p99 | recall@10 | min recall | exact share | p50 shared/per [95%] |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| n1000r200 | per | 5 | 57.2 | 62.4 | 1.0000 | 1.00 | 0.000 | - |
| n1000r200 | shared sized | 5 | 4058.6 | 4366.0 | 1.0000 | 1.00 | 0.000 | 70.906 [70.449, 71.440] |
| n1000r2000 | per | 5 | 149.8 | 171.6 | 1.0000 | 1.00 | 0.000 | - |
| n1000r2000 | shared sized | 5 | 4361.2 | 8422.7 | 0.9920 | 0.70 | 0.000 | 29.108 [28.888, 29.333] |
| n10000r200 | per | 5 | 57.4 | 62.6 | 1.0000 | 1.00 | 0.000 | - |
| n10000r200 | shared sized | 5 | 52826.5 | 59051.4 | 1.0000 | 1.00 | 0.000 | 919.824 [912.587, 926.713] |
| n10000r20 | per | 5 | 6.5 | 7.9 | 1.0000 | 1.00 | 0.000 | - |
| n10000r20 | shared sized | 5 | 741.1 | 762.7 | 1.0000 | 1.00 | 1.000 | 114.347 [110.021, 116.973] |
| n10000r20 | shared plain | 5 | 4063.9 | 4327.2 | 1.0000 | 1.00 | 0.000 | 626.990 [599.780, 643.728] |
| n100r200 | per | 5 | 45.9 | 58.4 | 1.0000 | 1.00 | 0.000 | - |
| n100r200 | shared sized | 5 | 1068.9 | 1245.4 | 1.0000 | 1.00 | 0.000 | 23.264 [23.086, 23.448] |
| n100r2000 | per | 5 | 146.4 | 165.9 | 1.0000 | 1.00 | 0.000 | - |
| n100r2000 | shared sized | 5 | 506.0 | 965.2 | 0.9998 | 0.80 | 0.000 | 3.456 [3.453, 3.460] |

## Footprint (growth over the baseline of the same JVM, after full collections; not timed)

| shape | layout | state | tiers | rows | heap MiB | heap KiB/tier | heap B/row | heap after search MiB | RSS MiB | RSS KiB/tier | RSS B/row | Java threads | OS threads | files | file bytes | bytesHeld MiB | permits |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| n10000r20 | per | empty | 10000 | 0 | 1127.1 | 115.4 | - | 1127.1 | 1211.2 | 124.0 | - | 0 | 10 | - | - | 164.9 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r20 | per | open | 10000 | 200000 | 1451.2 | 148.6 | 7608 | 1495.5 | 1678.2 | 171.9 | 8799 | 0 | 12 | 40000 | 703560000 | 471.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r20 | per | tail | 10000 | 200000 | 2400.9 | 245.9 | 12588 | 2400.9 | 2624.9 | 268.8 | 13762 | 0 | 9 | - | - | 1421.3 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r20 | shared | open | 1 | 200000 | 320.1 | 327833.1 | 1679 | 317.1 | 298.7 | 305844.0 | 1566 | 0 | 3 | 4 | 330568964 | 318.3 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r200 | per | open | 10000 | 2000000 | 4292.3 | 439.5 | 2250 | 4352.8 | 4719.3 | 483.3 | 2474 | 0 | 12 | 40000 | 3532445456 | 3268.9 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r200 | per | tail | 10000 | 2000000 | 10981.7 | 1124.5 | 5758 | 10981.7 | 11892.2 | 1217.8 | 6235 | 0 | 3 | - | - | 9893.4 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r200 | shared | open | 1 | 2000000 | 3203.3 | 3280168.4 | 1679 | 3209.1 | 3247.0 | 3324924.0 | 1702 | 0 | 11 | 4 | 3330969924 | 3207.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20 | per | empty | 1000 | 0 | 111.8 | 114.5 | - | 111.8 | 80.0 | 82.0 | - | 0 | 6 | - | - | 16.5 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20 | per | open | 1000 | 20000 | 145.1 | 148.5 | 7606 | 145.8 | 158.4 | 162.2 | 8304 | 0 | 7 | 4000 | 70356000 | 47.1 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20 | per | standalone | 1000 | 20000 | 242.9 | 248.7 | 12735 | 242.9 | 273.8 | 280.3 | 14354 | 1000 | 1008 | - | - | 142.1 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20 | per | tail | 1000 | 20000 | 240.7 | 246.4 | 12617 | 240.7 | 212.3 | 217.4 | 11130 | 0 | 10 | - | - | 142.1 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20 | shared | open | 1 | 20000 | 33.0 | 33741.0 | 1728 | 29.0 | 4.8 | 4876.0 | 250 | 0 | 1 | 4 | 33469084 | 32.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r200 | per | open | 1000 | 200000 | 425.9 | 436.2 | 2233 | 429.2 | 525.6 | 538.2 | 2756 | 0 | 16 | 4000 | 353244168 | 326.9 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r200 | per | tail | 1000 | 200000 | 1095.5 | 1121.8 | 5744 | 1095.5 | 1089.0 | 1115.1 | 5709 | 0 | 12 | - | - | 989.3 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r200 | shared | open | 1 | 200000 | 320.2 | 327835.7 | 1679 | 318.0 | 296.8 | 303952.0 | 1556 | 0 | 7 | 4 | 330642628 | 318.4 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r2000 | per | open | 1000 | 2000000 | 3255.0 | 3333.1 | 1707 | 3266.1 | 3902.0 | 3995.7 | 2046 | 0 | 9 | 4000 | 3290213040 | 3172.1 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r2000 | shared | open | 1 | 2000000 | 3203.3 | 3280168.7 | 1679 | 3208.5 | 3246.1 | 3323996.0 | 1702 | 0 | 9 | 4 | 3330478468 | 3206.7 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r20 | per | open | 100 | 2000 | 14.5 | 148.6 | 7608 | 11.0 | 4.9 | 49.8 | 2550 | 0 | 2 | 400 | 7035600 | 4.7 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r20 | per | tail | 100 | 2000 | 24.0 | 245.6 | 12576 | 24.0 | 6.7 | 68.7 | 3516 | 0 | 1 | - | - | 14.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r20 | shared | open | 1 | 2000 | 4.4 | 4534.6 | 2322 | 0.4 | 0.9 | 896.0 | 459 | 0 | -1 | 4 | 3359064 | 3.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r200 | per | open | 100 | 20000 | 42.4 | 434.2 | 2223 | 39.0 | 16.4 | 167.5 | 857 | 0 | 1 | 400 | 35324336 | 32.7 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r200 | per | tail | 100 | 20000 | 109.2 | 1118.2 | 5725 | 109.2 | 95.6 | 978.9 | 5012 | 0 | 5 | - | - | 98.9 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r200 | shared | open | 1 | 20000 | 32.9 | 33740.4 | 1728 | 29.1 | 6.0 | 6132.0 | 314 | 0 | 2 | 4 | 33460956 | 32.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r2000 | per | open | 100 | 200000 | 432.7 | 4430.6 | 2268 | 430.9 | 365.8 | 3745.5 | 1918 | 0 | 11 | 400 | 329024232 | 317.2 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r2000 | shared | open | 1 | 200000 | 324.2 | 331931.0 | 1699 | 321.9 | 311.5 | 318932.0 | 1633 | 0 | 4 | 4 | 330981888 | 318.7 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| skew | per | open | 1000 | 236000 | 547.1 | 560.2 | 2431 | 549.8 | 565.4 | 579.0 | 2512 | 0 | 14 | 4000 | 423559200 | 389.5 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |
| skew | per | tail | 1000 | 236000 | 771.3 | 789.8 | 3427 | 769.3 | 835.3 | 855.4 | 3711 | 0 | 8 | - | - | 564.9 | SEAL=51 MERGE=0 REBUILD=1 maxHeld=4 |
| skew | shared | open | 1 | 236000 | 377.6 | 386620.7 | 1678 | 375.5 | 371.4 | 380296.0 | 1650 | 0 | 8 | 4 | 391367240 | 376.8 | SEAL=1 MERGE=0 REBUILD=1 maxHeld=1 |

## Builds (information only, never compared)

| cell | rows | build s | checkpoint s | permits |
| --- | --- | --- | --- | --- |
| n10000r20-per | 200000 | 2 | 325.0 | SEAL=10000 MERGE=0 REBUILD=0 maxHeld=8 |
| n10000r20-shared | 200000 | 14 | 0.2 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n10000r200-per | 2000000 | 10 | 329.8 | SEAL=10000 MERGE=0 REBUILD=0 maxHeld=8 |
| n10000r200-shared | 2000000 | 286 | 1.5 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r20-per | 20000 | 0 | 33.1 | SEAL=1000 MERGE=0 REBUILD=0 maxHeld=8 |
| n1000r20-shared | 20000 | 2 | 0.1 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r200-per | 200000 | 1 | 33.4 | SEAL=1000 MERGE=0 REBUILD=0 maxHeld=8 |
| n1000r200-shared | 200000 | 13 | 0.2 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n1000r2000-per | 2000000 | 28 | 37.8 | SEAL=0 MERGE=0 REBUILD=1000 maxHeld=8 |
| n1000r2000-shared | 2000000 | 281 | 2.5 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r20-per | 2000 | 0 | 3.4 | SEAL=100 MERGE=0 REBUILD=0 maxHeld=8 |
| n100r20-shared | 2000 | 0 | 0.0 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r200-per | 20000 | 0 | 3.4 | SEAL=100 MERGE=0 REBUILD=0 maxHeld=8 |
| n100r200-shared | 20000 | 2 | 0.1 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| n100r2000-per | 200000 | 3 | 3.8 | SEAL=0 MERGE=0 REBUILD=100 maxHeld=8 |
| n100r2000-shared | 200000 | 13 | 0.2 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |
| skew-per | 236000 | 9 | 33.6 | SEAL=950 MERGE=0 REBUILD=50 maxHeld=8 |
| skew-shared | 236000 | 20 | 0.3 | SEAL=0 MERGE=0 REBUILD=1 maxHeld=1 |

## Runs that were unclean or failed

none

