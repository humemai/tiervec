tviter2-752-1m-20261224 (humemai/tiervec#752): the kit tviter2-752-100k-20261224 at 1,000,000 vectors, write stream only (600,000 operations, seed 1, development rows 0 to 1,599,999), the same builds, a fixed search effort (192). It names the tiervec version for the clean comparison; no other library runs here. No aging stream: do not run OUT=truth. The text below is the 100,000-row kit.
tviter2-752-100k-20261224 (humemai/tiervec#752): the second loop for tiervec changes at 100,000 vectors, 768 dimensions, seed 1: the write stream (60,000 operations) and the aging stream (810,000).
The same driver, adapter source (FROZEN_SHA), and data as tviter-752-100k-20261224, with one change: the search effort is FIXED and part of the label. In the first kit the driver chose it for each run, and one arm flipped between 96 and 120 (0.75 ms and 0.95 ms search p50), more than the arms differ. Here an arm is a short curve of recall against time.
An arm is one line of arms.tsv: a commit of the library and the adapter's params. The 4th column names the arm it is compared with (else base).

Labels. <arm>-write-<p or e>-f<effort>-rN (efforts 96 and 120; 80 and 160 allowed; N 1 to 5) and <arm>-aging-<p or e>-f<effort>-rN (efforts 320 and 240; others allowed).

Work folder of its own (/bulk/tk/tviter2-752-work; the mini: ~/build-scratch/tviter2-752-work), builds and truth files keyed by FROZEN_SHA. It copies nothing from the first kit's folder: truth makes its files again.
Hosts. The same kit runs unchanged on EX63 and on the mini. -e- is efficiency cores, -p- performance cores; the run refuses a claim with cpus of the other type. build, truth, and smoke run once on each host.
summary reads results/ and peers/<host>/: copy the other host's results folder to peers/<host>/ first.

Claims. Timed runs: 2 cpu, core_type as the label says, 5 GB, up to four side by side (three on the mini's performance cores); nothing is refused because of neighbors. build: 4 cpu, 8 GB. truth, smoke: 2 cpu, 5 GB. Summaries: 1 cpu, 1 GB.
Order: build, truth, smoke, then the groups below, then summary.

Add an arm: append one line to arms.tsv (tabs; the file is not in SHA256SUMS), then run build (only new commits are built; an arm that fails to build does not stop the others, and the label ends as failed), smoke (only arms without a pass), and its labels. Misspelled params are not detected: check the line.
A changed line needs a new name: results made with another line are left out of the summary.

Write stream: three rounds, three groups of four in each. A group is two arms, each at 96 and 120; a line of four goes on when its run ends. Written as arm:effort, run as <arm>-write-<c>-f<effort>-rN.
  r1: (loop:96 main:96 loop:120 main:120) (tail500:96 base:96 tail500:120 base:120) (tail1000:96 onegraph:96 tail1000:120 onegraph:120)
  r2: (tail1000:120 base:120 tail1000:96 base:96) (main:120 loop:120 main:96 loop:96) (onegraph:120 tail500:120 onegraph:96 tail500:96)
  r3: (onegraph:96 base:96 onegraph:120 base:120) (tail500:96 tail1000:96 tail500:120 tail1000:120) (main:96 loop:96 main:120 loop:120)
loop shares a group with main in every round, and tail500, tail1000, and onegraph each share one with base.
Aging stream, the same groups and rounds, with 320 in place of 96 and 240 in place of 120: <arm>-aging-<c>-f<effort>-rN.
An arm added later goes into a group with its comparison arm, three rounds, first in one of them.
Start with all write runs and aging r1.

Summary: one section per stream, host, and core type. A curve table (recall mean and lowest, search and back-to-back p50 and p99 for each arm and effort), then for each arm the search times at equal mean recall by linear interpolation (marked EXTRAPOLATED when the two arms' recalls do not overlap) and every measure at the same effort, with the difference in percent. "clear": at least three runs on both sides and every run of one side above every run of the other.

Seed 2 is held back: run truth-seed2 and the <arm>-seed2-... labels only for the arms that win with seed 1, their comparison arms, and base, then summary-seed2.

SHA256SUMS holds README.txt, config.env, run_ab.sh, and summary.py. They change only before the first run.
