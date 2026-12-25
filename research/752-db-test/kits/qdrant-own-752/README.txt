qdrant-own-752 (humemai/tiervec#752): Qdrant's own folder as the index (`qdrant-own`) against Qdrant the common way (`qdrant`), one write
stream at 100,000 rows. It measures the longest writer stall during bk_flush and the bytes written per changed row. Practice queries only, so
its recall is not a counted figure. Own forms are compared with own forms; `qdrant` is here to show what the change of form costs or saves.

Start `bash ./run_ab.sh` with OUT=<label>: build, data (both untimed), then qdrant-r1..r3 and qdrant-own-r1..r3 (timed; r4, r5 only where a
figure spreads more than 5%), then summary. Claim 2 cores of one type and 5 GB; run the two engines of a round side by side or one after the
other, the same way in every round. Disk under WORK: about 10 GB.
Set SHA in config.env first; that commit must be fetchable from REPO.
Results: results/$OUT/{result.jsonl, console.txt, HOST, RAN}. A label with RAN is not run again.
