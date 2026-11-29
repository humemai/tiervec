# tv217m summary

## cand: candidate policy, sift128, 200k base, 60k adds at 400/s

- r1: counted (main: throttle 0.0%, other processes 0.12 cores; PR: throttle 0.0%, other processes 0.09 cores)
- r2: counted (main: throttle 0.0%, other processes 0.09 cores; PR: throttle 0.0%, other processes 0.09 cores)
- r3: counted (main: throttle 0.0%, other processes 0.14 cores; PR: throttle 0.0%, other processes 0.16 cores)
- r4: counted (main: throttle 0.0%, other processes 0.23 cores; PR: throttle 0.0%, other processes 0.12 cores)
- r5: counted (main: throttle 0.0%, other processes 0.13 cores; PR: throttle 0.0%, other processes 0.18 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | PR | PR / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0763 (0.0757 to 0.0765) | 0.0768 (0.0746 to 0.0845) | 1.004 (0.975 to 1.116) |
| delay p99 ms | 12,959 (12,609 to 13,168) | 0.1400 (0.1370 to 0.1490) | 0.000 (0.000 to 0.000) |
| longest delay ms | 14,456 (14,106 to 14,666) | 4.04 (3.44 to 7.22) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0072 (0.0069 to 0.0074) | 0.0076 (0.0073 to 0.0085) | 1.042 (0.986 to 1.181) |
| longest time in add ms | 10,000 (10,000 to 10,000) | 0.3200 (0.2540 to 2.92) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 9,702 (9,616 to 9,837) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 97,465 (96,596 to 98,788) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 6.00 (6.00 to 6.00) |  |
| long merges | 2.00 (2.00 to 2.00) | 2.00 (2.00 to 2.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 34.35 (34.01 to 34.57) | 34.66 (34.38 to 35.38) | 1.018 (0.997 to 1.029) |
| merges | 17.00 (17.00 to 18.00) | 18.00 (17.00 to 18.00) | 1.000 (0.944 to 1.059) |
| stream s | 150 (150 to 150) | 150 (150 to 150) | 1.000 (1.000 to 1.000) |
| drain s | 0.6000 (0.4000 to 0.9000) | 0.2000 (0.0000 to 0.9000) | 0.400 (0.000 to 1.250) |
| peak MB held | 170 (170 to 174) | 171 (170 to 172) | 1.003 (0.981 to 1.009) |
| all searches | 15,001 (15,001 to 15,004) | 15,001 (15,001 to 15,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 836 (830 to 843) | 773 (764 to 782) | 0.922 (0.907 to 0.943) |
| all p99 us | 1,480 (1,421 to 1,530) | 1,496 (1,489 to 1,508) | 1.011 (0.986 to 1.054) |
| all recall | 0.9888 (0.9885 to 0.9893) | 0.9887 (0.9885 to 0.9889) | 1.000 (0.999 to 1.000) |
| all segments mean | 2.44 (2.44 to 2.45) | 2.96 (2.95 to 2.98) | 1.213 (1.209 to 1.216) |
| all segments max | 3.00 (3.00 to 3.00) | 6.00 (6.00 to 6.00) | 2.000 (2.000 to 2.000) |
| all tail mean | 3,005 (2,996 to 3,009) | 1,488 (1,486 to 1,489) | 0.496 (0.494 to 0.497) |
| long searches | 6,424 (6,403 to 6,459) | 6,539 (6,493 to 6,619) | 1.020 (1.011 to 1.025) |
| long p50 us | 704 (699 to 709) | 630 (624 to 639) | 0.895 (0.893 to 0.902) |
| long p99 us | 885 (883 to 902) | 808 (802 to 824) | 0.911 (0.897 to 0.933) |
| long recall | 0.9873 (0.9869 to 0.9881) | 0.9871 (0.9868 to 0.9874) | 1.000 (0.999 to 1.000) |
| long segments mean | 3.00 (3.00 to 3.00) | 4.14 (4.12 to 4.16) | 1.380 (1.373 to 1.387) |
| long segments max | 3.00 (3.00 to 3.00) | 6.00 (6.00 to 6.00) | 2.000 (2.000 to 2.000) |
| long tail mean | 5,534 (5,526 to 5,547) | 2,056 (2,042 to 2,062) | 0.372 (0.368 to 0.373) |

P1 (worst pair: longest delay 0.0005 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 0.922 (bound 1.10), p99 ratio 1.011 (bound 1.25), recall difference +0.00004 (bound -0.005): PASS
P2b, searches during long merges: p50 ratio 0.895 (bound 1.10), p99 ratio 0.911 (bound 1.25), recall difference -0.00008 (bound -0.005): PASS

## def: default policy, sift128, 200k base, 40k adds at 400/s (control)

- r1: counted (main: throttle 0.0%, other processes 0.20 cores; PR: throttle 0.0%, other processes 0.22 cores)
- r2: counted (main: throttle 0.0%, other processes 0.40 cores; PR: throttle 0.0%, other processes 0.44 cores)
- r3: counted (main: throttle 0.0%, other processes 0.14 cores; PR: throttle 0.0%, other processes 0.31 cores)
- r4: counted (main: throttle 0.0%, other processes 0.29 cores; PR: throttle 0.0%, other processes 0.28 cores)
- r5: counted (main: throttle 0.0%, other processes 0.18 cores; PR: throttle 0.0%, other processes 0.30 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | PR | PR / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0747 (0.0654 to 0.0771) | 0.0775 (0.0663 to 0.0808) | 1.005 (0.860 to 1.235) |
| delay p99 ms | 0.1460 (0.1450 to 0.1530) | 0.1510 (0.1480 to 0.1530) | 1.021 (0.993 to 1.048) |
| longest delay ms | 3.52 (3.38 to 3.80) | 3.45 (3.27 to 3.66) | 0.928 (0.874 to 1.083) |
| time in add p99 ms | 0.0097 (0.0093 to 0.0116) | 0.0102 (0.0095 to 0.0215) | 1.022 (0.879 to 2.263) |
| longest time in add ms | 0.4580 (0.2300 to 0.7800) | 0.2390 (0.2290 to 0.7150) | 0.941 (0.310 to 1.561) |
| adds late over 100 ms | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| back-pressure waits | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long merges | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| longest merge s | 0.2500 (0.2500 to 0.2600) | 0.2500 (0.2500 to 0.2600) | 1.000 (0.962 to 1.040) |
| merges | 4.00 (4.00 to 4.00) | 4.00 (4.00 to 4.00) | 1.000 (1.000 to 1.000) |
| stream s | 100 (100 to 100) | 100 (100 to 100) | 1.000 (1.000 to 1.000) |
| drain s | 0.3000 (0.3000 to 0.4000) | 0.3000 (0.3000 to 0.4000) | 1.000 (0.750 to 1.333) |
| peak MB held | 157 (157 to 157) | 157 (157 to 158) | 1.000 (1.000 to 1.008) |
| all searches | 10,000 (10,000 to 10,000) | 10,000 (10,000 to 10,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 2,656 (2,535 to 2,674) | 2,660 (2,582 to 2,682) | 1.003 (0.971 to 1.055) |
| all p99 us | 4,334 (4,280 to 4,412) | 4,398 (4,223 to 4,477) | 1.015 (0.981 to 1.029) |
| all recall | 0.9930 (0.9929 to 0.9933) | 0.9929 (0.9926 to 0.9934) | 1.000 (1.000 to 1.001) |
| all segments mean | 6.02 (6.02 to 6.02) | 6.02 (6.02 to 6.02) | 1.000 (1.000 to 1.000) |
| all segments max | 9.00 (9.00 to 9.00) | 9.00 (9.00 to 9.00) | 1.000 (1.000 to 1.000) |
| all tail mean | 1,036 (1,029 to 1,037) | 1,035 (1,029 to 1,038) | 1.000 (0.998 to 1.002) |
| long searches | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long p50 us | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long p99 us | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long recall | NA (NA to NA) | NA (NA to NA) | nan (nan to nan) |
| long segments mean | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long segments max | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long tail mean | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |

P3 (no seal beside a merge, no wait, in every counted run): PASS
P2a, all searches during the writes: p50 ratio 1.003 (bound 1.10), p99 ratio 1.015 (bound 1.25), recall difference -0.00024 (bound -0.005): PASS
P2b, searches during long merges: not applicable (fewer than 100 such searches in a run)

## defdel: default policy, sift128, 300k base, 31% deleted, 25k adds at 500/s

- r1: counted (main: throttle 0.0%, other processes 0.13 cores; PR: throttle 0.0%, other processes 0.09 cores)
- r2: counted (main: throttle 0.0%, other processes 0.11 cores; PR: throttle 0.0%, other processes 0.10 cores)
- r3: counted (main: throttle 0.0%, other processes 0.14 cores; PR: throttle 0.0%, other processes 0.09 cores)
- r4: counted (main: throttle 0.0%, other processes 0.05 cores; PR: throttle 0.0%, other processes 0.16 cores)
- r5: counted (main: throttle 0.0%, other processes 0.14 cores; PR: throttle 0.0%, other processes 0.21 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | PR | PR / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.1090 (0.0703 to 0.1114) | 0.1049 (0.0696 to 0.1077) | 0.968 (0.962 to 1.292) |
| delay p99 ms | 10,865 (10,604 to 11,186) | 0.1390 (0.1170 to 0.1530) | 0.000 (0.000 to 0.000) |
| longest delay ms | 11,362 (11,102 to 11,683) | 2.49 (1.82 to 3.11) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0079 (0.0069 to 0.0081) | 0.0081 (0.0070 to 0.0114) | 1.014 (0.974 to 1.425) |
| longest time in add ms | 10,000 (10,000 to 10,000) | 0.4370 (0.2240 to 0.8080) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 5,635 (5,504 to 5,795) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 45,255 (44,272 to 46,522) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 3.00 (3.00 to 3.00) |  |
| long merges | 1.00 (1.00 to 1.00) | 1.00 (1.00 to 1.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 27.32 (27.08 to 27.66) | 27.67 (27.48 to 28.08) | 1.012 (1.003 to 1.037) |
| merges | 1.00 (1.00 to 1.00) | 2.00 (2.00 to 2.00) | 2.000 (2.000 to 2.000) |
| stream s | 50.00 (50.00 to 50.00) | 50.00 (50.00 to 50.00) | 1.000 (1.000 to 1.000) |
| drain s | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| peak MB held | 208 (208 to 208) | 209 (209 to 210) | 1.002 (1.002 to 1.008) |
| all searches | 5,001 (5,001 to 5,001) | 5,001 (5,001 to 5,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 982 (964 to 990) | 1,186 (1,183 to 1,204) | 1.225 (1.196 to 1.241) |
| all p99 us | 3,485 (3,367 to 3,600) | 3,549 (3,377 to 3,566) | 1.003 (0.986 to 1.031) |
| all recall | 0.9944 (0.9943 to 0.9945) | 0.9944 (0.9941 to 0.9946) | 1.000 (1.000 to 1.000) |
| all segments mean | 2.92 (2.88 to 2.96) | 4.10 (4.10 to 4.10) | 1.404 (1.385 to 1.424) |
| all segments max | 8.00 (8.00 to 8.00) | 9.00 (9.00 to 9.00) | 1.125 (1.125 to 1.125) |
| all tail mean | 3,632 (3,592 to 3,674) | 1,578 (1,576 to 1,580) | 0.435 (0.429 to 0.440) |
| long searches | 2,733 (2,707 to 2,766) | 2,768 (2,748 to 2,809) | 1.012 (1.003 to 1.038) |
| long p50 us | 817 (810 to 836) | 909 (896 to 916) | 1.100 (1.086 to 1.127) |
| long p99 us | 1,078 (1,061 to 1,092) | 1,344 (1,333 to 1,356) | 1.245 (1.229 to 1.267) |
| long recall | 0.9956 (0.9955 to 0.9958) | 0.9958 (0.9955 to 0.9959) | 1.000 (1.000 to 1.000) |
| long segments mean | 1.00 (1.00 to 1.00) | 2.22 (2.21 to 2.25) | 2.220 (2.210 to 2.250) |
| long segments max | 1.00 (1.00 to 1.00) | 4.00 (4.00 to 4.00) | 4.000 (4.000 to 4.000) |
| long tail mean | 5,665 (5,641 to 5,694) | 2,031 (2,028 to 2,038) | 0.360 (0.357 to 0.360) |

P1 (worst pair: longest delay 0.0003 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 1.225 (bound 1.10), p99 ratio 1.003 (bound 1.25), recall difference +0.00006 (bound -0.005): FAIL
P2b, searches during long merges: p50 ratio 1.100 (bound 1.10), p99 ratio 1.245 (bound 1.25), recall difference +0.00018 (bound -0.005): PASS

## dbdel: default policy, dbpedia768, 100k base, 31% deleted, 16k adds at 500/s

- r1: counted (main: throttle 0.1%, other processes 0.02 cores; PR: throttle 0.0%, other processes 0.07 cores)
- r2: counted (main: throttle 0.5%, other processes 0.12 cores; PR: throttle 0.0%, other processes 0.11 cores)
- r3: counted (main: throttle 0.2%, other processes 0.02 cores; PR: throttle 0.0%, other processes 0.07 cores)
- r4: counted (main: throttle 1.4%, other processes 0.01 cores; PR: throttle 0.0%, other processes 0.04 cores)
- r5: counted (main: throttle 0.6%, other processes 0.11 cores; PR: throttle 0.0%, other processes 0.11 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | PR | PR / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0810 (0.0759 to 0.1264) | 0.0774 (0.0766 to 0.1207) | 0.961 (0.611 to 1.547) |
| delay p99 ms | 10,409 (10,318 to 10,550) | 0.1280 (0.1260 to 0.1740) | 0.000 (0.000 to 0.000) |
| longest delay ms | 10,727 (10,636 to 10,868) | 2.45 (1.52 to 3.68) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0088 (0.0075 to 0.0097) | 0.0079 (0.0075 to 0.0191) | 1.000 (0.837 to 1.969) |
| longest time in add ms | 10,000 (10,000 to 10,000) | 0.6860 (0.5050 to 1.25) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 5,320 (5,275 to 5,390) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 42,615 (42,399 to 43,331) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 3.00 (3.00 to 3.00) |  |
| long merges | 1.00 (1.00 to 1.00) | 1.00 (1.00 to 1.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 26.72 (26.60 to 26.85) | 30.94 (29.15 to 31.19) | 1.153 (1.096 to 1.169) |
| merges | 1.00 (1.00 to 1.00) | 1.00 (1.00 to 1.00) | 1.000 (1.000 to 1.000) |
| stream s | 32.00 (32.00 to 32.00) | 32.00 (32.00 to 32.00) | 1.000 (1.000 to 1.000) |
| drain s | 0.1000 (0.0000 to 0.2000) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| peak MB held | 374 (374 to 374) | 384 (384 to 386) | 1.027 (1.026 to 1.031) |
| all searches | 3,201 (3,200 to 3,201) | 3,200 (3,200 to 3,201) | 1.000 (1.000 to 1.000) |
| all p50 us | 2,808 (2,781 to 2,825) | 2,798 (2,758 to 2,811) | 0.996 (0.976 to 1.011) |
| all p99 us | 6,455 (6,067 to 6,698) | 5,818 (4,706 to 8,127) | 0.885 (0.769 to 1.259) |
| all recall | 0.9913 (0.9911 to 0.9915) | 0.9919 (0.9915 to 0.9924) | 1.000 (1.000 to 1.001) |
| all segments mean | 1.23 (1.22 to 1.23) | 2.31 (2.30 to 2.36) | 1.885 (1.870 to 1.919) |
| all segments max | 3.00 (3.00 to 3.00) | 5.00 (5.00 to 5.00) | 1.667 (1.667 to 1.667) |
| all tail mean | 5,497 (5,468 to 5,527) | 2,775 (2,667 to 2,811) | 0.505 (0.488 to 0.512) |
| long searches | 2,672 (2,660 to 2,686) | 3,094 (2,916 to 3,119) | 1.153 (1.096 to 1.169) |
| long p50 us | 2,682 (2,661 to 2,690) | 2,753 (2,708 to 2,780) | 1.027 (1.011 to 1.037) |
| long p99 us | 3,403 (3,393 to 3,420) | 4,012 (3,938 to 4,038) | 1.176 (1.159 to 1.190) |
| long recall | 0.9911 (0.9909 to 0.9914) | 0.9918 (0.9914 to 0.9924) | 1.001 (1.000 to 1.001) |
| long segments mean | 1.00 (1.00 to 1.00) | 2.22 (2.11 to 2.24) | 2.220 (2.110 to 2.240) |
| long segments max | 1.00 (1.00 to 1.00) | 4.00 (4.00 to 4.00) | 4.000 (4.000 to 4.000) |
| long tail mean | 5,606 (5,605 to 5,619) | 2,835 (2,792 to 2,838) | 0.506 (0.497 to 0.506) |

P1 (worst pair: longest delay 0.0003 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 0.996 (bound 1.10), p99 ratio 0.885 (bound 1.25), recall difference +0.00047 (bound -0.005): PASS
P2b, searches during long merges: p50 ratio 1.027 (bound 1.10), p99 ratio 1.176 (bound 1.25), recall difference +0.00053 (bound -0.005): PASS

## Decision by the posted rules

- P3: True; P1 passes in ['cand', 'defdel', 'dbdel'] of the applicable ['cand', 'defdel', 'dbdel']; P2 failures: ['defdel all']
- B (opt-in)

## Layouts (information only)

| file | layout | split beam | recall at ef 100 | p50 us at ef 100 | p50 us at recall 0.95 | at 0.99 |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| layout-db | extra0_tail8000 | false | 0.98800 | 2093.94 | 1496.03 | 2168.49 |
| layout-db | extra0_tail8000 | true | 0.98800 | 2042.67 | 1484.43 | 2142.67 |
| layout-db | extra0_tail4000 | false | 0.98650 | 1179.54 | 695.41 | 1399.10 |
| layout-db | extra0_tail4000 | true | 0.98650 | 1178.86 | 695.36 | 1377.03 |
| layout-db | extra1_tail4000 | false | 0.98810 | 1749.92 | 928.32 | 1937.15 |
| layout-db | extra1_tail4000 | true | 0.98540 | 1286.78 | 801.46 | 1578.06 |
| layout-db | extra2_tail4000 | false | 0.98920 | 2390.85 | 1220.24 | 2501.14 |
| layout-db | extra2_tail4000 | true | 0.98480 | 1447.62 | 932.34 | 1800.47 |
| layout-db | extra4_tail4000 | false | 0.98990 | 3631.22 | 1731.13 | 3709.31 |
| layout-db | extra4_tail4000 | true | 0.98030 | 1640.87 | 1188.32 | 2643.07 |
| layout-sift | extra0_tail8000 | false | 0.99310 | 504.61 | 325.19 | 466.54 |
| layout-sift | extra0_tail8000 | true | 0.99310 | 509.05 | 324.32 | 467.19 |
| layout-sift | extra0_tail4000 | false | 0.99260 | 406.06 | 232.99 | 373.26 |
| layout-sift | extra0_tail4000 | true | 0.99260 | 408.46 | 233.31 | 375.61 |
| layout-sift | extra1_tail4000 | false | 0.99260 | 481.31 | 265.02 | 440.18 |
| layout-sift | extra1_tail4000 | true | 0.99240 | 426.18 | 247.26 | 395.88 |
| layout-sift | extra2_tail4000 | false | 0.99330 | 565.79 | 308.55 | 516.28 |
| layout-sift | extra2_tail4000 | true | 0.99260 | 449.86 | 273.81 | 419.66 |
| layout-sift | extra4_tail4000 | false | 0.99320 | 756.91 | 401.06 | 681.40 |
| layout-sift | extra4_tail4000 | true | 0.99090 | 499.97 | 311.27 | 474.18 |
| layout-sift | extra8_tail4000 | false | 0.99370 | 1266.07 | 635.79 | 1109.55 |
| layout-sift | extra8_tail4000 | true | 0.99000 | 601.92 | 433.42 | 615.42 |
