## Per arm and round

| arm | round | search_p50_ms | search_p99_ms | add_p99_ms | add_service_p99_ms | stall_ms_total | backpressure_waits | cpu_s_per_1000_writes | rows_built_per_row_written | peak_tail_rows | recall_at_10 | wall_s | searches_scored | failures |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| hf2 | 1 | 2.3155 | 5.2376 | 0.5986 | 0.0103 | 122.343 | 1 | 0.5601 | 2.4093 | 4512 | 0.999 | 20.0 | 4000 | 0 |
| hf2 | 2 | 3.2976 | 7.7957 | 0.4448 | 0.0077 | 108.945 | 1 | 0.6101 | 2.119 | 4527 | 0.998 | 20.0 | 4000 | 0 |
| hf2 | 3 | 2.2822 | 154.9811 | 0.6151 | 0.0153 | 152.252 | 0 | 0.569 | 2.4517 | 4476 | 0.998 | 20.0 | 4000 | 0 |
| hf2 | 4 | 2.752 | 6.1339 | 0.7368 | 0.0075 | 152.127 | 4 | 0.5912 | 2.2101 | 4568 | 1.0 | 20.0 | 4000 | 0 |
| hf2 | 5 | 3.4364 | 6.8474 | 0.6949 | 0.0083 | 132.707 | 1 | 0.6434 | 2.0797 | 4639 | 0.996 | 20.0 | 4000 | 0 |
| hf4 | 1 | 1.9457 | 5.7738 | 1.1527 | 0.0091 | 206.575 | 3 | 0.6886 | 2.9127 | 8380 | 0.999 | 20.0 | 4000 | 0 |
| hf4 | 2 | 2.3221 | 6.7073 | 1.4168 | 0.0107 | 209.652 | 3 | 0.7076 | 2.6888 | 8400 | 1.0 | 20.0 | 4000 | 0 |
| hf4 | 3 | 2.3726 | 11.3196 | 1.643 | 0.0087 | 229.092 | 3 | 0.704 | 2.7089 | 8398 | 0.999 | 20.0 | 4000 | 0 |
| hf4 | 4 | 2.4405 | 8.3297 | 0.5484 | 0.0058 | 167.144 | 2 | 0.7041 | 2.8515 | 8422 | 0.999 | 20.0 | 4000 | 0 |
| hf4 | 5 | 3.0869 | 200.8818 | 0.9904 | 0.007 | 179.831 | 1 | 0.7208 | 2.5168 | 8522 | 0.999 | 20.0 | 4000 | 0 |
| hf8 | 1 | 2.3386 | 70.2651 | 1.6485 | 0.0103 | 230.812 | 0 | 0.6778 | 2.5079 | 9014 | 0.999 | 20.0 | 4000 | 0 |
| hf8 | 2 | 2.5977 | 35.7932 | 2.2061 | 0.0095 | 241.869 | 0 | 0.6932 | 2.4 | 8974 | 1.0 | 20.0 | 4000 | 0 |
| hf8 | 3 | 2.6594 | 460.1848 | 1.6069 | 0.006 | 223.408 | 0 | 0.6886 | 2.5111 | 9094 | 0.998 | 20.0 | 4000 | 0 |
| hf8 | 4 | 3.365 | 40.8398 | 4.5028 | 0.0065 | 348.059 | 0 | 0.6982 | 2.1621 | 8969 | 0.999 | 20.0 | 4000 | 0 |
| hf8 | 5 | 2.3675 | 371.8385 | 4.7288 | 0.014 | 398.929 | 0 | 0.6781 | 2.6027 | 8984 | 0.997 | 20.0 | 4000 | 0 |

Rows without scored searches or with failed maintenance: 0

## Paired ratio to hf4 (same round), median [lowest, highest] over rounds

| arm | metric | median | lowest | highest | rounds |
|---|---|---|---|---|---|
| hf2 | search_p50_ms | 1.128 | 0.962 | 1.420 | 5 |
| hf2 | search_p99_ms | 0.907 | 0.034 | 13.691 | 5 |
| hf2 | add_p99_ms | 0.519 | 0.314 | 1.344 | 5 |
| hf2 | stall_ms_total | 0.665 | 0.520 | 0.910 | 5 |
| hf2 | cpu_s_per_1000_writes | 0.840 | 0.808 | 0.893 | 5 |
| hf2 | rows_built_per_row_written | 0.826 | 0.775 | 0.905 | 5 |
| hf2 | peak_tail_rows | 0.539 | 0.533 | 0.544 | 5 |
| hf8 | search_p50_ms | 1.121 | 0.767 | 1.379 | 5 |
| hf8 | search_p99_ms | 5.336 | 1.851 | 40.654 | 5 |
| hf8 | add_p99_ms | 1.557 | 0.978 | 8.211 | 5 |
| hf8 | stall_ms_total | 1.154 | 0.975 | 2.218 | 5 |
| hf8 | cpu_s_per_1000_writes | 0.980 | 0.941 | 0.992 | 5 |
| hf8 | rows_built_per_row_written | 0.893 | 0.758 | 1.034 | 5 |
| hf8 | peak_tail_rows | 1.068 | 1.054 | 1.083 | 5 |
spread of the first three paired ratios hf2 search_p99_ms: 10.999 (above 0.05: rounds 4 and 5 count)
spread of the first three paired ratios hf8 search_p99_ms: 2.902 (above 0.05: rounds 4 and 5 count)
spread of the first three paired ratios hf2 cpu_s_per_1000_writes: 0.066 (above 0.05: rounds 4 and 5 count)
spread of the first three paired ratios hf8 cpu_s_per_1000_writes: 0.006

## Decision (rule in the README, fixed before any scored run)

hf2 recall within 0.005 of hf4 in every round: yes (lowest difference -0.0030000000000000027)
hf8 recall within 0.005 of hf4 in every round: yes (lowest difference -0.0020000000000000018)
hf2 moves (search p99 median <= 0.90 and every round < 1, add p99 median <= 1.25, CPU median <= 1.25): no
hf8 moves (CPU per 1000 writes median <= 0.80 and every round < 1, search p99 median <= 1.10, add p99 never above hf4): no
VERDICT: hardTailFactor stays 4
