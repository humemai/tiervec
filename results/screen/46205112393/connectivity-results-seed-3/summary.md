## Connectivity trace, seed 3

```
RUN lanes=8 kernels=vector runbookSha256=8be6237aa630f08cc9ab5fee3f9297f1da7a5d37095da2cfb5b0c4f097e98b9d seed=3 dim=768 rows=10000 collections=1 turnover=15.0 clusters=8 searchesPerWrite=0.125 checkpoints=15 queries=100 maxBatch=50 latent=768
REPLAY violations=0 added=160000 deleted=105000 recallChurnMean=0.9700 recallFinal=0.9730
SUM phase=writes comparisons=74 newlyCut=4797 reconnected=0 cutSavedByDeadRows=0 cutSavedByPrunedEdges=4796 cutSavedByBoth=4796 cutSavedByOldEntry=0 edgesPruned=773763 edgesSourceGone=3199304 edgesTargetGone=3403846 edgesGained=3349333 crossPruned=794 crossSourceGone=3968 crossTargetGone=4084 crossGained=2171
SUM phase=consolidate comparisons=74 newlyCut=29566 reconnected=26091 cutSavedByDeadRows=22858 cutSavedByPrunedEdges=2616 cutSavedByBoth=22934 cutSavedByOldEntry=0 edgesPruned=1370408 edgesSourceGone=0 edgesTargetGone=0 edgesGained=6662269 crossPruned=3118 crossSourceGone=0 crossTargetGone=0 crossGained=10680
CHECKPOINT n=0 unreached=0 listedByNone=0
CHECKPOINT n=1 unreached=0 listedByNone=34
CHECKPOINT n=2 unreached=0 listedByNone=49
CHECKPOINT n=3 unreached=0 listedByNone=36
CHECKPOINT n=4 unreached=0 listedByNone=34
CHECKPOINT n=5 unreached=1562 listedByNone=53
CHECKPOINT n=6 unreached=3083 listedByNone=62
CHECKPOINT n=7 unreached=900 listedByNone=61
CHECKPOINT n=8 unreached=1695 listedByNone=43
CHECKPOINT n=9 unreached=0 listedByNone=35
CHECKPOINT n=10 unreached=2558 listedByNone=52
CHECKPOINT n=11 unreached=2447 listedByNone=53
CHECKPOINT n=12 unreached=0 listedByNone=33
CHECKPOINT n=13 unreached=1469 listedByNone=51
CHECKPOINT n=14 unreached=859 listedByNone=50
CHECKPOINT n=15 unreached=8469 listedByNone=54
```
