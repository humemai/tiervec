## Connectivity trace, seed 1

```
RUN lanes=16 kernels=vector runbookSha256=fe44f195f0e610266db88121c65e021e5ce17966848f28b21d7a633867de4881 seed=1 dim=768 rows=10000 collections=1 turnover=15.0 clusters=8 searchesPerWrite=0.125 checkpoints=15 queries=100 maxBatch=50 latent=768
REPLAY violations=0 added=160000 deleted=105000 recallChurnMean=0.9772 recallFinal=0.9800
SUM phase=writes comparisons=74 newlyCut=4253 reconnected=784 cutSavedByDeadRows=0 cutSavedByPrunedEdges=2462 cutSavedByBoth=2462 cutSavedByOldEntry=887 edgesPruned=771702 edgesSourceGone=3197362 edgesTargetGone=3406161 edgesGained=3359519 crossPruned=532 crossSourceGone=3269 crossTargetGone=3556 crossGained=1873
SUM phase=consolidate comparisons=74 newlyCut=46978 reconnected=44788 cutSavedByDeadRows=22416 cutSavedByPrunedEdges=3317 cutSavedByBoth=24202 cutSavedByOldEntry=0 edgesPruned=1365281 edgesSourceGone=0 edgesTargetGone=0 edgesGained=6651742 crossPruned=2702 crossSourceGone=0 crossTargetGone=0 crossGained=9236
CHECKPOINT n=0 unreached=0 listedByNone=0
CHECKPOINT n=1 unreached=0 listedByNone=43
CHECKPOINT n=2 unreached=0 listedByNone=40
CHECKPOINT n=3 unreached=0 listedByNone=26
CHECKPOINT n=4 unreached=0 listedByNone=34
CHECKPOINT n=5 unreached=8523 listedByNone=62
CHECKPOINT n=6 unreached=835 listedByNone=52
CHECKPOINT n=7 unreached=8418 listedByNone=81
CHECKPOINT n=8 unreached=4105 listedByNone=77
CHECKPOINT n=9 unreached=1473 listedByNone=54
CHECKPOINT n=10 unreached=906 listedByNone=47
CHECKPOINT n=11 unreached=2 listedByNone=34
CHECKPOINT n=12 unreached=5254 listedByNone=65
CHECKPOINT n=13 unreached=0 listedByNone=41
CHECKPOINT n=14 unreached=0 listedByNone=34
CHECKPOINT n=15 unreached=19 listedByNone=58
```
