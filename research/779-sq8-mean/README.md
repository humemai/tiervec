# 8-bit codes about the mean of a segment (#779)

**Result:** subtracting the mean of a segment before SQ8 coding (`graph.sq8Centered`) helps the index without a rescore (`graph.sq8Only`) and does nothing measurable for the walk that rescores in fp32. The coding error of a vector falls 22.4 times on wiki-cohere-768 and 3.1 times on caselaw-1536. Code distances per query at equal `ef` do not change.

- **wiki-cohere-768**: coding error 3.990e-04 to 1.778e-05; exact scan over the codes 0.9714 to 0.9944. `sq8Only` at `ef` 640 (fp32 build): 0.9568 to 0.9907. With the rescore, the largest change of the mean recall at any `ef` of either build is 0.0075.
- **caselaw-1536**: coding error 9.187e-05 to 2.928e-05; exact scan over the codes 0.9938 to 0.9968. `sq8Only` at `ef` 640 (fp32 build): 0.9870 to 0.9928. With the rescore, the largest change of the mean recall at any `ef` of either build is 0.0034.

Limits: two sets, both cosine, 100,000 rows, one segment, untimed, on a shared laptop. Dot and L2 are covered by tests of the distances, not by a recall measurement. The offline scan ranks a row by the squared distance to its decoded form (`2 q.r - |r|^2`), and the library's cosine code score is `q.r`, so the offline recall columns are not the library's recall; the graph tables use the library's scorer. The graph builds here have no fp16 copy, so they do not take the path of #642, where the codes are made from fp16 rows. The graph builds ran with 4 threads, so two runs of a seed give two graphs. Three other model families of screen S33 (`gte-small` among them) ran as screen S48 on GitHub runners, below.

Merges under `graph.sq8Only`: the rows exist as codes alone, so a merge that rebuilds codes them about the mean of its largest input, the mean that most of them were coded about. In the last offline table that keeps the error where one coding left it; with a new mean each round (drawn there from a random half of the rows, more drift than like data gives) it grows. The rows of the smaller inputs are coded a second time, once. The cost is that the kept mean is not updated while merges build from codes, so rows that differ from the older data are coded about its mean; how much that loses on drifting data was not measured. Where the vectors exist (fp32, fp16, a host column, the SQLite adapter) a merge that rebuilds takes a new mean from them.

Files: `offline.py` (step 1), `measure.sh` and the ignored test `measure779` in `rust/src/sq8mean_tests.rs` (the graph runs), `raw/`, `tables.py` (writes this file).

### Graph: recall@10 at equal `ef`, flag off and on (mean of 3 seeds)

**wiki-cohere-768**: 100,000 rows, 1000 queries, cosine, `M` 16, `efConstruction` 200

Graph built on fp32 (the in-memory tiers):

| ef | rescore, off | rescore, on | code distances, off / on | sq8Only, off | sq8Only, on | code distances, off / on |
|---|---:|---:|---:|---:|---:|---:|
| 20 | 0.8169 | 0.8157 | 606 / 604 | 0.8052 | 0.8142 | 606 / 604 |
| 40 | 0.9104 | 0.9106 | 957 / 956 | 0.8878 | 0.9074 | 957 / 956 |
| 80 | 0.9648 | 0.9639 | 1627 / 1626 | 0.9319 | 0.9580 | 1627 / 1626 |
| 160 | 0.9878 | 0.9876 | 2869 / 2868 | 0.9495 | 0.9803 | 2869 / 2868 |
| 320 | 0.9974 | 0.9974 | 5080 / 5079 | 0.9557 | 0.9890 | 5080 / 5079 |
| 640 | 0.9991 | 0.9991 | 8896 / 8896 | 0.9568 | 0.9907 | 8896 / 8896 |

Graph built on the codes (the SQLite adapter):

| ef | rescore, off | rescore, on | code distances, off / on | sq8Only, off | sq8Only, on | code distances, off / on |
|---|---:|---:|---:|---:|---:|---:|
| 20 | 0.8170 | 0.8138 | 606 / 602 | 0.8046 | 0.8122 | 606 / 602 |
| 40 | 0.9142 | 0.9106 | 957 / 955 | 0.8912 | 0.9074 | 957 / 955 |
| 80 | 0.9655 | 0.9634 | 1628 / 1626 | 0.9327 | 0.9575 | 1628 / 1626 |
| 160 | 0.9867 | 0.9881 | 2871 / 2869 | 0.9487 | 0.9807 | 2871 / 2869 |
| 320 | 0.9968 | 0.9974 | 5084 / 5080 | 0.9551 | 0.9890 | 5084 / 5080 |
| 640 | 0.9989 | 0.9990 | 8907 / 8900 | 0.9566 | 0.9906 | 8907 / 8900 |

**caselaw-1536**: 100,000 rows, 1000 queries, cosine, `M` 16, `efConstruction` 200

Graph built on fp32 (the in-memory tiers):

| ef | rescore, off | rescore, on | code distances, off / on | sq8Only, off | sq8Only, on | code distances, off / on |
|---|---:|---:|---:|---:|---:|---:|
| 20 | 0.9059 | 0.9055 | 492 / 492 | 0.8998 | 0.9029 | 492 / 492 |
| 40 | 0.9557 | 0.9558 | 771 / 772 | 0.9469 | 0.9519 | 771 / 772 |
| 80 | 0.9800 | 0.9800 | 1267 / 1267 | 0.9700 | 0.9755 | 1267 / 1267 |
| 160 | 0.9904 | 0.9903 | 2124 / 2123 | 0.9799 | 0.9854 | 2124 / 2123 |
| 320 | 0.9952 | 0.9951 | 3572 / 3573 | 0.9842 | 0.9898 | 3572 / 3573 |
| 640 | 0.9984 | 0.9984 | 5988 / 5988 | 0.9870 | 0.9928 | 5988 / 5988 |

Graph built on the codes (the SQLite adapter):

| ef | rescore, off | rescore, on | code distances, off / on | sq8Only, off | sq8Only, on | code distances, off / on |
|---|---:|---:|---:|---:|---:|---:|
| 20 | 0.9067 | 0.9089 | 493 / 492 | 0.9006 | 0.9062 | 493 / 492 |
| 40 | 0.9566 | 0.9573 | 772 / 770 | 0.9478 | 0.9533 | 772 / 770 |
| 80 | 0.9810 | 0.9807 | 1268 / 1267 | 0.9709 | 0.9762 | 1268 / 1267 |
| 160 | 0.9909 | 0.9907 | 2125 / 2123 | 0.9804 | 0.9858 | 2125 / 2123 |
| 320 | 0.9954 | 0.9954 | 3575 / 3573 | 0.9843 | 0.9900 | 3575 / 3573 |
| 640 | 0.9985 | 0.9983 | 5992 / 5988 | 0.9870 | 0.9927 | 5992 / 5988 |

### Offline: exact scan over the codes (no graph)

**wiki-cohere-768**: 100,000 rows, 500 queries

| coding | mean squared error | recall@10, query not coded | recall@10, query coded |
|---|---:|---:|---:|
| one range per vector (today) | 3.990e-04 | 0.9714 | 0.9666 |
| one range per dimension (20,000-row sample) | 2.998e-05 | 0.9912 | 0.9894 |
| rotated, per vector | 4.982e-05 | 0.9908 | 0.9892 |
| mean subtracted, per vector | 1.778e-05 | 0.9944 | 0.9942 |
| mean subtracted and rotated, per vector | 1.594e-05 | 0.9960 | 0.9948 |

**caselaw-1536**: 100,000 rows, 500 queries

| coding | mean squared error | recall@10, query not coded | recall@10, query coded |
|---|---:|---:|---:|
| one range per vector (today) | 9.187e-05 | 0.9938 | 0.9920 |
| one range per dimension (20,000-row sample) | 4.677e-05 | 0.9966 | 0.9948 |
| rotated, per vector | 5.765e-05 | 0.9964 | 0.9940 |
| mean subtracted, per vector | 2.928e-05 | 0.9968 | 0.9946 |
| mean subtracted and rotated, per vector | 2.503e-05 | 0.9968 | 0.9958 |

### Offline: the same rows coded again and again, each time about another mean

Coded again about the mean of a random half of the rows, a new one each round:

| codings | wiki-cohere-768: error | wiki-cohere-768: recall@10 | caselaw-1536: error | caselaw-1536: recall@10 |
|---|---:|---:|---:|---:|
| 1 | 1.779e-05 | 0.9938 | 2.928e-05 | 0.9972 |
| 2 | 2.708e-05 | 0.9910 | 4.160e-05 | 0.9944 |
| 3 | 4.001e-05 | 0.9880 | 5.589e-05 | 0.9908 |
| 4 | 5.246e-05 | 0.9840 | 7.532e-05 | 0.9890 |
| 5 | 6.432e-05 | 0.9808 | 9.814e-05 | 0.9858 |
| 6 | 8.022e-05 | 0.9792 | 1.193e-04 | 0.9838 |
| 7 | 9.364e-05 | 0.9758 | 1.468e-04 | 0.9808 |
| 8 | 1.072e-04 | 0.9760 | 1.696e-04 | 0.9796 |

Coded again about the kept mean, that of all rows:

| codings | wiki-cohere-768: error | wiki-cohere-768: recall@10 | caselaw-1536: error | caselaw-1536: recall@10 |
|---|---:|---:|---:|---:|
| 1 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 2 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 3 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 4 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 5 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 6 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 7 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |
| 8 | 1.778e-05 | 0.9944 | 2.928e-05 | 0.9968 |

## Screen S48: the bars of S33 on three other model families

GitHub runners, run `51151428345` at commit `f9c1f066`, 3 seeds; the later change to merges does not touch these arms, which seal one segment. A bar is met when the arm reaches the recall at some `ef` with at most 1.5 times the code distances of the rescored walk without the mean. `sq8Only`, fp32 build:

| set | mean subtracted | largest recall@10, lowest to highest seed | seeds meeting 0.95 | seeds meeting 0.99 |
|---|---:|---:|---:|---:|
| gte-small | off | 0.9200 to 0.9201 | 0 of 3 | 0 of 3 |
| gte-small | on | 0.9798 to 0.9798 | 3 of 3 | 0 of 3 |
| mxbai-large | off | 0.9942 to 0.9943 | 3 of 3 | 2 of 3 |
| mxbai-large | on | 0.9976 to 0.9979 | 3 of 3 | 3 of 3 |
| minilm | off | 0.9947 to 0.9949 | 3 of 3 | 1 of 3 |
| minilm | on | 0.9946 to 0.9948 | 3 of 3 | 1 of 3 |

<details><summary>Every arm and seed (`report_screen.py results/screen/51151428345`)</summary>

| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| gte-small-seed-1 | sq8 with rescore, fp32 build | 1.0000 | 20 | 397 | 1.00 | 60 | 767 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8 centered with rescore, fp32 build | 1.0000 | 20 | 397 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8Only, fp32 build | 0.9201 | not reached | - | - | not reached | - | - | 0.0022 |
| gte-small-seed-1 | sq8Only centered, fp32 build | 0.9798 | 30 | 499 | 1.26 | not reached | - | - | 0.0006 |
| gte-small-seed-1 | sq8 with rescore, build on codes | 1.0000 | 20 | 399 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8 centered with rescore, build on codes | 1.0000 | 20 | 398 | 1.00 | 60 | 767 | 1.00 | 0.0000 |
| gte-small-seed-2 | sq8 with rescore, fp32 build | 0.9999 | 20 | 397 | 1.00 | 60 | 764 | 1.00 | 0.0000 |
| gte-small-seed-2 | sq8 centered with rescore, fp32 build | 0.9999 | 20 | 397 | 1.00 | 60 | 765 | 1.00 | 0.0000 |
| gte-small-seed-2 | sq8Only, fp32 build | 0.9200 | not reached | - | - | not reached | - | - | 0.0022 |
| gte-small-seed-2 | sq8Only centered, fp32 build | 0.9798 | 20 | 397 | 1.00 | not reached | - | - | 0.0006 |
| gte-small-seed-2 | sq8 with rescore, build on codes | 0.9999 | 20 | 398 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-2 | sq8 centered with rescore, build on codes | 0.9999 | 20 | 397 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-3 | sq8 with rescore, fp32 build | 0.9999 | 20 | 395 | 1.00 | 60 | 763 | 1.00 | 0.0000 |
| gte-small-seed-3 | sq8 centered with rescore, fp32 build | 0.9999 | 20 | 396 | 1.00 | 60 | 765 | 1.00 | 0.0000 |
| gte-small-seed-3 | sq8Only, fp32 build | 0.9200 | not reached | - | - | not reached | - | - | 0.0022 |
| gte-small-seed-3 | sq8Only centered, fp32 build | 0.9798 | 30 | 497 | 1.26 | not reached | - | - | 0.0006 |
| gte-small-seed-3 | sq8 with rescore, build on codes | 0.9999 | 20 | 397 | 1.01 | 60 | 765 | 1.00 | 0.0000 |
| gte-small-seed-3 | sq8 centered with rescore, build on codes | 0.9999 | 20 | 396 | 1.00 | 60 | 765 | 1.00 | 0.0000 |
| minilm-seed-1 | sq8 with rescore, fp32 build | 1.0000 | 60 | 1158 | 1.00 | 200 | 2926 | 1.00 | 0.0000 |
| minilm-seed-1 | sq8 centered with rescore, fp32 build | 1.0000 | 60 | 1159 | 1.00 | 200 | 2927 | 1.00 | 0.0000 |
| minilm-seed-1 | sq8Only, fp32 build | 0.9949 | 60 | 1158 | 1.00 | 400 | 5074 | 1.73 | 0.0014 |
| minilm-seed-1 | sq8Only centered, fp32 build | 0.9948 | 60 | 1159 | 1.00 | 400 | 5075 | 1.73 | 0.0016 |
| minilm-seed-1 | sq8 with rescore, build on codes | 1.0000 | 60 | 1157 | 1.00 | 200 | 2924 | 1.00 | 0.0000 |
| minilm-seed-1 | sq8 centered with rescore, build on codes | 1.0000 | 60 | 1157 | 1.00 | 200 | 2926 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8 with rescore, fp32 build | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8 centered with rescore, fp32 build | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8Only, fp32 build | 0.9949 | 60 | 1156 | 1.00 | 280 | 3828 | 1.31 | 0.0014 |
| minilm-seed-2 | sq8Only centered, fp32 build | 0.9948 | 60 | 1156 | 1.00 | 280 | 3829 | 1.31 | 0.0016 |
| minilm-seed-2 | sq8 with rescore, build on codes | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8 centered with rescore, build on codes | 1.0000 | 60 | 1157 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8 with rescore, fp32 build | 0.9998 | 60 | 1162 | 1.00 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8 centered with rescore, fp32 build | 0.9998 | 60 | 1162 | 1.00 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8Only, fp32 build | 0.9947 | 60 | 1162 | 1.00 | 400 | 5080 | 1.73 | 0.0014 |
| minilm-seed-3 | sq8Only centered, fp32 build | 0.9946 | 60 | 1162 | 1.00 | 400 | 5080 | 1.73 | 0.0016 |
| minilm-seed-3 | sq8 with rescore, build on codes | 0.9999 | 40 | 871 | 0.75 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8 centered with rescore, build on codes | 0.9999 | 60 | 1162 | 1.00 | 200 | 2933 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8 with rescore, fp32 build | 0.9998 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8 centered with rescore, fp32 build | 0.9997 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8Only, fp32 build | 0.9942 | 20 | 491 | 1.00 | 80 | 1298 | 1.25 | 0.0017 |
| mxbai-large-seed-1 | sq8Only centered, fp32 build | 0.9976 | 20 | 491 | 1.00 | 80 | 1298 | 1.25 | 0.0008 |
| mxbai-large-seed-1 | sq8 with rescore, build on codes | 0.9999 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8 centered with rescore, build on codes | 0.9998 | 20 | 490 | 1.00 | 60 | 1040 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8 with rescore, fp32 build | 0.9999 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8 centered with rescore, fp32 build | 0.9999 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8Only, fp32 build | 0.9943 | 20 | 493 | 1.00 | 100 | 1548 | 1.48 | 0.0017 |
| mxbai-large-seed-2 | sq8Only centered, fp32 build | 0.9978 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0008 |
| mxbai-large-seed-2 | sq8 with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1043 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8 centered with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
| mxbai-large-seed-3 | sq8 with rescore, fp32 build | 0.9999 | 20 | 492 | 1.00 | 40 | 775 | 1.00 | 0.0000 |
| mxbai-large-seed-3 | sq8 centered with rescore, fp32 build | 1.0000 | 20 | 492 | 1.00 | 40 | 775 | 1.00 | 0.0000 |
| mxbai-large-seed-3 | sq8Only, fp32 build | 0.9943 | 20 | 492 | 1.00 | 80 | 1298 | 1.67 | 0.0017 |
| mxbai-large-seed-3 | sq8Only centered, fp32 build | 0.9979 | 20 | 492 | 1.00 | 60 | 1041 | 1.34 | 0.0008 |
| mxbai-large-seed-3 | sq8 with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1043 | 1.34 | 0.0000 |
| mxbai-large-seed-3 | sq8 centered with rescore, build on codes | 0.9999 | 20 | 493 | 1.00 | 60 | 1042 | 1.34 | 0.0000 |

</details>
