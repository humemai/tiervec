//! Research only (tiervec#752): copies of the tier's graph in another row order (`crate::relayout`).

use super::*;

fn parse(spec: &str) -> (&str, bool, bool) {
    let (name, how) = spec.split_once('+').unwrap_or((spec, ""));
    (name, how == "one" || how == "huge", how == "huge")
}

impl TieredIndex {
    /// `TV_RENUMBER`: the segments that a rebuild or a merge built from all rows, not yet published, get another row order. One that has
    /// a file already keeps its order, since the file holds it.
    pub(super) fn renumber_built(&self, built: &mut [(Segment, Option<PendingFile>)]) {
        let Some(name) = crate::relayout::switch() else {
            return;
        };
        if lock(&self.write).cfg.grows() {
            for (segment, _) in built.iter_mut().filter(|b| b.1.is_none()) {
                segment.renumber(name);
            }
        }
    }

    /// Research only: the largest segment of the tier in the layout `spec`, as a segment of its own. `orig` shares nothing either: it is
    /// `base`.
    #[doc(hidden)]
    pub fn research_layout(&self, spec: &str) -> Segment {
        let (name, one, big) = parse(spec);
        let segs = lock(&self.write).segs.clone();
        let part = segs
            .iter()
            .max_by_key(|p| p.rows())
            .expect("a sealed segment");
        let order = crate::relayout::order(&part.segment, name);
        crate::relayout::permuted(&part.segment, &order, one, big)
    }

    /// Research only: puts that copy in the place of the segment. For a tier of one segment without hidden rows, and no other thread.
    #[doc(hidden)]
    pub fn research_apply(&self, spec: &str) {
        let copy = self.research_layout(spec);
        let mut w = lock(&self.write);
        assert!(w.segs.len() == 1 && w.segs[0].hidden_marks().is_empty());
        w.segs = Arc::new(vec![Arc::new(SealedPart::fresh(copy, None))]);
        self.publish(&w);
    }
}
