# tv217m summary

## cand: candidate policy, sift128, 200k base, 60k adds at 400/s

- r1: counted (main: throttle 0.0%, other processes 0.13 cores; fold: throttle 0.0%, other processes 0.09 cores)
- r2: counted (main: throttle 0.0%, other processes 0.14 cores; fold: throttle 0.0%, other processes 0.15 cores)
- r3: counted (main: throttle 0.0%, other processes 0.06 cores; fold: throttle 0.0%, other processes 0.12 cores)
- r4: counted (main: throttle 0.0%, other processes 0.17 cores; fold: throttle 0.0%, other processes 0.16 cores)
- r5: counted (main: throttle 0.0%, other processes 0.18 cores; fold: throttle 0.0%, other processes 0.29 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | fold | fold / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0768 (0.0760 to 0.0847) | 0.0768 (0.0694 to 0.0774) | 1.001 (0.819 to 1.018) |
| delay p99 ms | 13,055 (12,502 to 13,148) | 0.1380 (0.1370 to 0.1460) | 0.000 (0.000 to 0.000) |
| longest delay ms | 14,552 (13,999 to 14,645) | 3.50 (3.11 to 4.32) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0075 (0.0071 to 0.0174) | 0.0075 (0.0071 to 0.0086) | 0.986 (0.443 to 1.147) |
| longest time in add ms | 10,000 (10,000 to 10,001) | 0.2800 (0.2430 to 0.5960) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 9,766 (9,635 to 9,848) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 98,150 (96,804 to 98,946) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 6.00 (6.00 to 6.00) |  |
| long merges | 2.00 (2.00 to 2.00) | 2.00 (2.00 to 2.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 34.46 (33.90 to 34.58) | 35.09 (34.87 to 36.14) | 1.023 (1.015 to 1.048) |
| merges | 17.00 (17.00 to 18.00) | 17.00 (17.00 to 17.00) | 1.000 (0.944 to 1.000) |
| rows built by merges | 679,288 (678,679 to 684,652) | 678,105 (678,063 to 678,154) | 0.998 (0.990 to 0.999) |
| stream s | 150 (150 to 150) | 150 (150 to 150) | 1.000 (1.000 to 1.000) |
| drain s | 0.8000 (0.5000 to 0.9000) | 0.6000 (0.4000 to 1.70) | 0.889 (0.571 to 2.125) |
| peak MB held | 170 (170 to 178) | 170 (170 to 171) | 1.000 (0.956 to 1.009) |
| all searches | 15,001 (15,001 to 15,007) | 15,001 (15,001 to 15,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 833 (830 to 841) | 762 (756 to 770) | 0.916 (0.905 to 0.925) |
| all p99 us | 1,458 (1,429 to 1,484) | 1,462 (1,343 to 1,480) | 0.998 (0.927 to 1.025) |
| all recall | 0.9892 (0.9887 to 0.9892) | 0.9889 (0.9886 to 0.9890) | 1.000 (0.999 to 1.000) |
| all segments mean | 2.45 (2.44 to 2.45) | 2.96 (2.96 to 2.97) | 1.208 (1.208 to 1.213) |
| all segments max | 3.00 (3.00 to 3.00) | 6.00 (6.00 to 6.00) | 2.000 (2.000 to 2.000) |
| all tail mean | 3,002 (3,000 to 3,006) | 1,486 (1,482 to 1,488) | 0.495 (0.494 to 0.495) |
| long searches | 6,439 (6,406 to 6,465) | 6,563 (6,555 to 6,598) | 1.019 (1.016 to 1.025) |
| long p50 us | 701 (695 to 704) | 627 (591 to 639) | 0.891 (0.841 to 0.912) |
| long p99 us | 886 (879 to 893) | 814 (808 to 820) | 0.918 (0.904 to 0.926) |
| long recall | 0.9878 (0.9870 to 0.9881) | 0.9874 (0.9869 to 0.9876) | 1.000 (0.999 to 1.000) |
| long segments mean | 3.00 (3.00 to 3.00) | 4.14 (4.14 to 4.15) | 1.380 (1.380 to 1.383) |
| long segments max | 3.00 (3.00 to 3.00) | 6.00 (6.00 to 6.00) | 2.000 (2.000 to 2.000) |
| long tail mean | 5,542 (5,529 to 5,550) | 2,052 (2,041 to 2,056) | 0.371 (0.368 to 0.371) |

P1 (worst pair: longest delay 0.0003 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 0.916 (bound 1.10), p99 ratio 0.998 (bound 1.25), recall difference -0.00020 (bound -0.005): PASS
P2b, searches during long merges: p50 ratio 0.891 (bound 1.10), p99 ratio 0.918 (bound 1.25), recall difference -0.00042 (bound -0.005): PASS

Periods of cand (declared in advance, information only):

| period | pairs | searches main / fold | p50 us main / fold | p50 ratio median (min to max) | p99 us main / fold | p99 ratio | recall difference | segments mean main / fold |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| before | 5 | 5511 / 5510 | 1109 / 1097 | 0.990 (0.924 to 1.041) | 1483 / 1486 | 1.001 | +0.00014 | 1.98 / 1.98 |
| during | 5 | 6439 / 6563 | 701 / 627 | 0.892 (0.841 to 0.910) | 886 / 814 | 0.919 | -0.00042 | 3.00 / 4.14 |
| between | 5 | 3035 / 2929 | 1104 / 1066 | 0.999 (0.951 to 1.017) | 1476 / 1487 | 1.003 | -0.00019 | 2.13 / 2.15 |

- merges after the long merge, main (medians): 0 merges, 0 rows; the first: 0 rows, 0.00 s, 0.39 s after it
- segments at the end, main: median 2; first counted pair [244209,15699]
- merges after the long merge, fold (medians): 0 merges, 0 rows; the first: 0 rows, 0.00 s
- segments at the end, fold: median 2; first counted pair [246021,12008]

## def: default policy, sift128, 200k base, 40k adds at 400/s (control)

- r1: counted (main: throttle 0.0%, other processes 0.16 cores; fold: throttle 0.0%, other processes 0.22 cores)
- r2: counted (main: throttle 0.0%, other processes 0.40 cores; fold: throttle 0.0%, other processes 0.31 cores)
- r3: counted (main: throttle 0.0%, other processes 0.16 cores; fold: throttle 0.0%, other processes 0.17 cores)
- r4: counted (main: throttle 0.0%, other processes 0.12 cores; fold: throttle 0.0%, other processes 0.24 cores)
- r5: counted (main: throttle 0.0%, other processes 0.16 cores; fold: throttle 0.0%, other processes 0.20 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | fold | fold / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0768 (0.0684 to 0.0779) | 0.0732 (0.0652 to 0.0771) | 0.988 (0.848 to 1.037) |
| delay p99 ms | 0.1450 (0.1420 to 0.1580) | 0.1470 (0.1450 to 0.1540) | 1.014 (0.961 to 1.062) |
| longest delay ms | 3.85 (3.45 to 4.27) | 3.96 (3.38 to 13.41) | 0.932 (0.927 to 3.882) |
| time in add p99 ms | 0.0096 (0.0093 to 0.0112) | 0.0096 (0.0091 to 0.0132) | 0.968 (0.827 to 1.375) |
| longest time in add ms | 0.2590 (0.2510 to 0.2970) | 0.2530 (0.2380 to 0.3070) | 1.000 (0.801 to 1.223) |
| adds late over 100 ms | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| back-pressure waits | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long merges | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| longest merge s | 0.2500 (0.2500 to 0.2500) | 0.2500 (0.2500 to 0.2500) | 1.000 (1.000 to 1.000) |
| merges | 4.00 (4.00 to 4.00) | 4.00 (4.00 to 4.00) | 1.000 (1.000 to 1.000) |
| rows built by merges | 32,000 (32,000 to 32,000) | 32,000 (32,000 to 32,000) | 1.000 (1.000 to 1.000) |
| stream s | 100 (100 to 100) | 100 (100 to 100) | 1.000 (1.000 to 1.000) |
| drain s | 0.4000 (0.3000 to 0.4000) | 0.3000 (0.3000 to 0.4000) | 0.750 (0.750 to 1.333) |
| peak MB held | 157 (157 to 157) | 157 (157 to 158) | 1.000 (1.000 to 1.008) |
| all searches | 10,000 (10,000 to 10,000) | 10,000 (10,000 to 10,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 2,644 (2,514 to 2,674) | 2,630 (2,508 to 2,682) | 0.998 (0.969 to 1.019) |
| all p99 us | 4,353 (4,191 to 4,386) | 4,294 (4,104 to 4,381) | 0.983 (0.964 to 0.999) |
| all recall | 0.9929 (0.9928 to 0.9933) | 0.9931 (0.9928 to 0.9932) | 1.000 (1.000 to 1.000) |
| all segments mean | 6.02 (6.02 to 6.02) | 6.02 (6.02 to 6.03) | 1.000 (1.000 to 1.002) |
| all segments max | 9.00 (9.00 to 9.00) | 9.00 (9.00 to 9.00) | 1.000 (1.000 to 1.000) |
| all tail mean | 1,036 (1,032 to 1,039) | 1,035 (1,030 to 1,037) | 0.998 (0.998 to 0.999) |
| long searches | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long p50 us | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long p99 us | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long recall | NA (NA to NA) | NA (NA to NA) | nan (nan to nan) |
| long segments mean | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long segments max | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| long tail mean | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |

P3 (no seal beside a merge, no wait, in every counted run): PASS
P2a, all searches during the writes: p50 ratio 0.998 (bound 1.10), p99 ratio 0.983 (bound 1.25), recall difference -0.00001 (bound -0.005): PASS
P2b, searches during long merges: not applicable (fewer than 100 such searches in a run)

## defdel: default policy, sift128, 300k base, 31% deleted, 25k adds at 500/s

- r1: counted (main: throttle 0.0%, other processes 0.13 cores; fold: throttle 0.0%, other processes 0.10 cores)
- r2: counted (main: throttle 0.0%, other processes 0.10 cores; fold: throttle 0.0%, other processes 0.06 cores)
- r3: counted (main: throttle 0.0%, other processes 0.27 cores; fold: throttle 0.0%, other processes 0.26 cores)
- r4: counted (main: throttle 0.0%, other processes 0.11 cores; fold: throttle 0.0%, other processes 0.24 cores)
- r5: counted (main: throttle 0.0%, other processes 0.10 cores; fold: throttle 0.0%, other processes 0.09 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | fold | fold / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0895 (0.0677 to 0.1064) | 0.0813 (0.0679 to 0.1069) | 0.908 (0.638 to 1.579) |
| delay p99 ms | 10,829 (10,639 to 11,224) | 0.1370 (0.1110 to 0.1440) | 0.000 (0.000 to 0.000) |
| longest delay ms | 11,327 (11,137 to 11,721) | 2.23 (1.57 to 3.11) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0080 (0.0076 to 0.0084) | 0.0076 (0.0072 to 0.0084) | 1.000 (0.881 to 1.105) |
| longest time in add ms | 10,000 (10,000 to 10,000) | 0.2940 (0.2200 to 0.6510) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 5,617 (5,522 to 5,814) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 45,017 (44,383 to 46,722) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 3.00 (3.00 to 3.00) |  |
| long merges | 1.00 (1.00 to 1.00) | 1.00 (1.00 to 1.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 27.30 (27.14 to 27.68) | 28.03 (27.77 to 28.15) | 1.026 (1.013 to 1.035) |
| merges | 1.00 (1.00 to 1.00) | 2.00 (2.00 to 2.00) | 2.000 (2.000 to 2.000) |
| rows built by merges | 207,000 (207,000 to 207,000) | 219,010 (219,004 to 219,015) | 1.058 (1.058 to 1.058) |
| stream s | 50.00 (50.00 to 50.00) | 50.00 (50.00 to 50.00) | 1.000 (1.000 to 1.000) |
| drain s | 0.0000 (0.0000 to 0.0000) | 0.0000 (0.0000 to 0.0000) |  |
| peak MB held | 208 (208 to 208) | 210 (209 to 210) | 1.008 (1.002 to 1.008) |
| all searches | 5,001 (5,001 to 5,001) | 5,001 (5,001 to 5,001) | 1.000 (1.000 to 1.000) |
| all p50 us | 975 (958 to 1,002) | 1,147 (1,144 to 1,157) | 1.176 (1.155 to 1.203) |
| all p99 us | 3,555 (3,389 to 3,617) | 3,440 (3,281 to 3,484) | 0.961 (0.952 to 0.982) |
| all recall | 0.9944 (0.9941 to 0.9944) | 0.9945 (0.9942 to 0.9946) | 1.000 (1.000 to 1.000) |
| all segments mean | 2.93 (2.87 to 2.96) | 3.57 (3.55 to 3.58) | 1.218 (1.206 to 1.247) |
| all segments max | 8.00 (8.00 to 8.00) | 8.00 (8.00 to 8.00) | 1.000 (1.000 to 1.000) |
| all tail mean | 3,621 (3,598 to 3,686) | 1,580 (1,577 to 1,583) | 0.436 (0.428 to 0.440) |
| long searches | 2,730 (2,714 to 2,768) | 2,803 (2,777 to 2,815) | 1.026 (1.013 to 1.035) |
| long p50 us | 823 (811 to 848) | 904 (894 to 918) | 1.102 (1.066 to 1.116) |
| long p99 us | 1,070 (1,060 to 1,088) | 1,329 (1,304 to 1,332) | 1.233 (1.219 to 1.253) |
| long recall | 0.9955 (0.9954 to 0.9957) | 0.9957 (0.9957 to 0.9958) | 1.000 (1.000 to 1.000) |
| long segments mean | 1.00 (1.00 to 1.00) | 2.25 (2.23 to 2.26) | 2.250 (2.230 to 2.260) |
| long segments max | 1.00 (1.00 to 1.00) | 4.00 (4.00 to 4.00) | 4.000 (4.000 to 4.000) |
| long tail mean | 5,662 (5,641 to 5,699) | 2,033 (2,031 to 2,034) | 0.359 (0.357 to 0.361) |

P1 (worst pair: longest delay 0.0003 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 1.176 (bound 1.10), p99 ratio 0.961 (bound 1.25), recall difference +0.00018 (bound -0.005): FAIL
P2b, searches during long merges: p50 ratio 1.102 (bound 1.10), p99 ratio 1.233 (bound 1.25), recall difference +0.00021 (bound -0.005): FAIL

Periods of defdel (declared in advance, information only):

| period | pairs | searches main / fold | p50 us main / fold | p50 ratio median (min to max) | p99 us main / fold | p99 ratio | recall difference | segments mean main / fold |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| during | 5 | 2730 / 2803 | 823 / 904 | 1.102 (1.066 to 1.117) | 1069 / 1329 | 1.233 | +0.00021 | 1.00 / 2.25 |
| after | 5 | 2269 / 2193 | 2349 / 2284 | 0.963 (0.955 to 0.981) | 3754 / 3617 | 0.963 | +0.00016 | 5.25 / 5.28 |

- merges after the long merge, main (medians): 0 merges, 0 rows; the first: 0 rows, 0.00 s
- segments at the end, main: median 8; first counted pair [207000,8001,5811,2000,2000,2000,2000,2000]
- merges after the long merge, fold (medians): 1 merges, 12010 rows; the first: 12010 rows, 0.42 s, 0.04 s after it
- segments at the end, fold: median 8; first counted pair [207000,12004,2099,2000,2000,2000,2000,2000]

## dbdel: default policy, dbpedia768, 100k base, 31% deleted, 16k adds at 500/s

- r1: counted (main: throttle 0.0%, other processes 0.09 cores; fold: throttle 0.0%, other processes 0.09 cores)
- r2: counted (main: throttle 0.6%, other processes 0.05 cores; fold: throttle 0.0%, other processes 0.01 cores)
- r3: counted (main: throttle 0.5%, other processes 0.02 cores; fold: throttle 0.2%, other processes 0.04 cores)
- r4: counted (main: throttle 0.2%, other processes 0.05 cores; fold: throttle 0.0%, other processes -0.00 cores)
- r5: counted (main: throttle 0.0%, other processes 0.09 cores; fold: throttle 0.7%, other processes 0.05 cores)

5 counted pairs of 5: READ

| figure (median over pairs) | main | fold | fold / main per pair: median (min to max) |
| --- | ---: | ---: | ---: |
| delay p50 ms | 0.0831 (0.0801 to 0.1261) | 0.0785 (0.0764 to 0.1169) | 0.945 (0.633 to 1.459) |
| delay p99 ms | 10,387 (10,277 to 10,404) | 0.1330 (0.1080 to 0.1440) | 0.000 (0.000 to 0.000) |
| longest delay ms | 10,705 (10,595 to 10,721) | 2.96 (1.58 to 4.08) | 0.000 (0.000 to 0.000) |
| time in add p99 ms | 0.0091 (0.0075 to 0.0104) | 0.0077 (0.0069 to 0.0107) | 0.973 (0.758 to 1.085) |
| longest time in add ms | 10,000 (10,000 to 10,000) | 1.03 (0.6590 to 1.41) | 0.000 (0.000 to 0.000) |
| adds late over 100 ms | 5,309 (5,254 to 5,317) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| back-pressure waits | 42,693 (42,225 to 42,740) | 0.0000 (0.0000 to 0.0000) | 0.000 (0.000 to 0.000) |
| seals beside a merge | 0.0000 (0.0000 to 0.0000) | 3.00 (3.00 to 3.00) |  |
| long merges | 1.00 (1.00 to 1.00) | 1.00 (1.00 to 1.00) | 1.000 (1.000 to 1.000) |
| longest merge s | 26.67 (26.57 to 26.70) | 31.31 (31.09 to 31.62) | 1.173 (1.166 to 1.190) |
| merges | 1.00 (1.00 to 1.00) | 2.00 (1.00 to 2.00) | 2.000 (1.000 to 2.000) |
| rows built by merges | 69,000 (69,000 to 69,000) | 81,013 (69,000 to 81,045) | 1.174 (1.000 to 1.175) |
| stream s | 32.00 (32.00 to 32.00) | 32.00 (32.00 to 32.00) | 1.000 (1.000 to 1.000) |
| drain s | 0.2000 (0.1000 to 0.2000) | 2.00 (1.80 to 2.40) | 10.500 (9.000 to 24.000) |
| peak MB held | 374 (374 to 374) | 386 (386 to 386) | 1.031 (1.031 to 1.031) |
| all searches | 3,201 (3,200 to 3,201) | 3,201 (3,201 to 3,201) | 1.000 (1.000 to 1.000) |
| all p50 us | 2,789 (2,779 to 2,827) | 2,803 (2,640 to 2,822) | 0.991 (0.950 to 1.008) |
| all p99 us | 6,562 (6,160 to 6,678) | 3,985 (3,891 to 4,068) | 0.611 (0.593 to 0.634) |
| all recall | 0.9910 (0.9908 to 0.9912) | 0.9915 (0.9912 to 0.9919) | 1.001 (1.000 to 1.001) |
| all segments mean | 1.23 (1.22 to 1.23) | 2.29 (2.27 to 2.30) | 1.862 (1.846 to 1.877) |
| all segments max | 3.00 (3.00 to 3.00) | 5.00 (4.00 to 5.00) | 1.667 (1.333 to 1.667) |
| all tail mean | 5,494 (5,471 to 5,505) | 2,825 (2,781 to 2,892) | 0.514 (0.506 to 0.529) |
| long searches | 2,667 (2,658 to 2,671) | 3,130 (3,109 to 3,162) | 1.173 (1.166 to 1.190) |
| long p50 us | 2,662 (2,650 to 2,698) | 2,783 (2,615 to 2,818) | 1.034 (0.983 to 1.050) |
| long p99 us | 3,411 (3,382 to 3,422) | 3,988 (3,892 to 4,069) | 1.179 (1.141 to 1.190) |
| long recall | 0.9907 (0.9906 to 0.9910) | 0.9915 (0.9911 to 0.9919) | 1.001 (1.000 to 1.001) |
| long segments mean | 1.00 (1.00 to 1.00) | 2.25 (2.23 to 2.26) | 2.250 (2.230 to 2.260) |
| long segments max | 1.00 (1.00 to 1.00) | 4.00 (4.00 to 4.00) | 4.000 (4.000 to 4.000) |
| long tail mean | 5,609 (5,597 to 5,615) | 2,844 (2,814 to 2,886) | 0.507 (0.501 to 0.516) |

P1 (worst pair: longest delay 0.0004 of main's, bound 0.25; waits 0.0000 of main's, bound 0.10): PASS
P2a, all searches during the writes: p50 ratio 0.991 (bound 1.10), p99 ratio 0.611 (bound 1.25), recall difference +0.00053 (bound -0.005): PASS
P2b, searches during long merges: p50 ratio 1.034 (bound 1.10), p99 ratio 1.179 (bound 1.25), recall difference +0.00066 (bound -0.005): PASS

Periods of dbdel (declared in advance, information only):

| period | pairs | searches main / fold | p50 us main / fold | p50 ratio median (min to max) | p99 us main / fold | p99 ratio | recall difference | segments mean main / fold |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| during | 5 | 2667 / 3131 | 2662 / 2783 | 1.033 (0.983 to 1.050) | 3411 / 3988 | 1.179 | +0.00066 | 1.00 / 2.25 |
| after | 4 | 530 / 75 | 4858 / 3146 | 0.651 (0.626 to 0.682) | 7020 / 3806 | 0.540 | +0.00015 | 2.37 / 4.46 |

- merges after the long merge, main (medians): 0 merges, 0 rows; the first: 0 rows, 0.00 s
- segments at the end, main: median 4; first counted pair [69000,8001,5989,2000]
- merges after the long merge, fold (medians): 1 merges, 12013 rows; the first: 12013 rows, 2.27 s, 0.40 s after it
- segments at the end, fold: median 3; first counted pair [69000,3527,12028]

## Decision by the posted rules

- P3: True; P1 passes in ['cand', 'defdel', 'dbdel'] of the applicable ['cand', 'defdel', 'dbdel']; P2 failures: ['defdel all', 'defdel long']
- opt-in

