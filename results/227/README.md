# #227: heap per tier against `bytesHeld()`

Used heap after full collections minus a baseline in the same JVM, per tier, before (`6c1fa22`) and after the task log change. Run [46319308456](https://github.com/humemai/tiervec/actions/runs/46319308456), Temurin 25, one run per cell, not timed. The result is posted on [#239](https://github.com/humemai/tiervec/pull/239#issuecomment-7264504421).

`runs/before.txt` and `runs/after.txt` hold one line per cell, and `runs/histogram-*.txt` the bytes per class of 1,000 empty tiers. The `-XX:+UseSerialGC` lines include the dead space that the Serial collector leaves by default, so I do not use them. To measure again: `./run.sh CLASSES_BEFORE CLASSES_AFTER OUT`.
