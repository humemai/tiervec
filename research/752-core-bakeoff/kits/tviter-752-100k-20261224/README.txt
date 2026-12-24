tviter-752-100k-20261224 (humemai/tiervec#752): a fast loop for tiervec changes at 100,000 vectors, 768 dimensions, seed 1: the write stream (60,000 operations) and the aging stream (810,000).
One driver and one adapter source for every arm (FROZEN_SHA, the commit of the fair round). An arm is one line of arms.tsv: a commit of the library and the adapter's params.
base is the fair round's picked tiervec setting at the fair round's commit. main is today's main: it has other changes since base, so tail, links, and both are also compared with main.
links does not have #850 (it changes only the SQLite adapter, which this adapter does not use).

Hosts. The same kit runs unchanged on EX63 and on the mini (config.env picks the paths). Every arm is compared with base on the same host and core type only.
The core type is in the label: -e- for efficiency cores, -p- for performance cores; the run refuses a claim with cpus of the other type. build, truth, and smoke run once on each host.
summary reads results/ and peers/<host>/: copy the other host's results folder to peers/<host>/ first, for example peers/mini/base-write-e-r1/.
On the mini a performance core has two threads and an efficiency core one.

Claims. Timed runs: 2 cpu, core_type as the label says (-p- performance, -e- efficiency), 5 GB, up to four side by side (three on the mini's performance cores); nothing is refused because of neighbors. build: 4 cpu, 8 GB. truth, smoke: 2 cpu, 5 GB. Summaries: 1 cpu, 1 GB.
Order: build, truth, smoke, then the groups below, then summary.

Add an arm: append one line to arms.tsv (tabs; the file is not in SHA256SUMS), then run build (only the new commit is built), smoke (only the arm without a pass), and its labels.
A changed line needs a new name: results made with another line are left out of the summary.

Write stream, seven arms, five rounds, four at a time in this order (a line goes on when its run ends, so groups overlap a little). One label after the other (<arm>-write-<p or e>-rN):
  r1: base main tail links both onegraph efbuild
  r2: links efbuild base both tail main onegraph
  r3: tail onegraph main efbuild base links both
  r4: both base onegraph tail efbuild links main
  r5: efbuild links both main onegraph tail base
Aging stream, three rounds (<arm>-aging-<p or e>-rN):
  r1: base tail links main both onegraph efbuild
  r2: onegraph main efbuild links base both tail
  r3: efbuild both tail onegraph main base links
Start with all write runs and aging r1.

Seed 2 is held back: run truth-seed2 and <arm>-seed2-write-<p or e>-rN and <arm>-seed2-aging-<p or e>-rN only for base and the arms that win with seed 1, then summary-seed2.

SHA256SUMS holds README.txt, config.env, run_ab.sh, and summary.py. They change only before the first run.
