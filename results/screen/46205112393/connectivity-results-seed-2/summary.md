## Connectivity trace, seed 2

```
RUN lanes=16 kernels=vector runbookSha256=4a95eaa58908fcd9566d6b2007e1f76d8a68a6c481c8f0c7fa0ba31f7f114fc6 seed=2 dim=768 rows=10000 collections=1 turnover=15.0 clusters=8 searchesPerWrite=0.125 checkpoints=15 queries=100 maxBatch=50 latent=768
REPLAY violations=0 added=160000 deleted=105000 recallChurnMean=0.9750 recallFinal=0.9720
SUM phase=writes comparisons=74 newlyCut=6016 reconnected=843 cutSavedByDeadRows=0 cutSavedByPrunedEdges=3649 cutSavedByBoth=3649 cutSavedByOldEntry=2364 edgesPruned=777031 edgesSourceGone=3204568 edgesTargetGone=3421122 edgesGained=3356549 crossPruned=507 crossSourceGone=3597 crossTargetGone=3679 crossGained=1643
SUM phase=consolidate comparisons=74 newlyCut=27090 reconnected=24646 cutSavedByDeadRows=14391 cutSavedByPrunedEdges=7534 cutSavedByBoth=21056 cutSavedByOldEntry=0 edgesPruned=1380891 edgesSourceGone=0 edgesTargetGone=0 edgesGained=6687328 crossPruned=3128 crossSourceGone=0 crossTargetGone=0 crossGained=10005
CHECKPOINT n=0 unreached=0 listedByNone=0
CHECKPOINT n=1 unreached=0 listedByNone=41
CHECKPOINT n=2 unreached=0 listedByNone=48
CHECKPOINT n=3 unreached=0 listedByNone=32
CHECKPOINT n=4 unreached=0 listedByNone=35
CHECKPOINT n=5 unreached=8 listedByNone=48
CHECKPOINT n=6 unreached=6 listedByNone=44
CHECKPOINT n=7 unreached=2456 listedByNone=49
CHECKPOINT n=8 unreached=4859 listedByNone=81
CHECKPOINT n=9 unreached=1678 listedByNone=51
CHECKPOINT n=10 unreached=2303 listedByNone=64
CHECKPOINT n=11 unreached=1946 listedByNone=44
CHECKPOINT n=12 unreached=5 listedByNone=37
CHECKPOINT n=13 unreached=1060 listedByNone=34
CHECKPOINT n=14 unreached=3857 listedByNone=64
CHECKPOINT n=15 unreached=6836 listedByNone=85
```
