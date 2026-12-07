package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.locks.ReentrantReadWriteLock;
import java.util.function.LongPredicate;

/** The harness reference: exact fp32 scan under a read-write lock. Must give recall 1.0; used to test the harness itself. */
public final class BruteForceIndex implements VecIndex {
    private final int dim;
    private final Metric metric;
    private final ReentrantReadWriteLock lock = new ReentrantReadWriteLock();
    private final ArrayList<float[]> vecs = new ArrayList<>();
    private final ArrayList<Long> ids = new ArrayList<>();
    private final Map<Long, Integer> slot = new HashMap<>();

    public BruteForceIndex(int dim, Metric metric) { this.dim = dim; this.metric = metric; }

    @Override public int dim() { return dim; }
    @Override public Metric metric() { return metric; }

    @Override public void add(long id, float[] v) {
        if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
        lock.writeLock().lock();
        try {
            final Integer s = slot.get(id);
            if (s != null) { vecs.set(s, v.clone()); return; }
            slot.put(id, vecs.size()); vecs.add(v.clone()); ids.add(id);
        } finally { lock.writeLock().unlock(); }
    }

    @Override public boolean delete(long id) {
        lock.writeLock().lock();
        try {
            final Integer s = slot.remove(id);
            if (s == null) return false;
            final int last = vecs.size() - 1;
            if (s != last) { vecs.set(s, vecs.get(last)); final Long lid = ids.get(last); ids.set(s, lid); slot.put(lid, s); }
            vecs.remove(last); ids.remove(last);
            return true;
        } finally { lock.writeLock().unlock(); }
    }

    @Override public Hit[] search(float[] q, int k, LongPredicate allow) {
        final TopK top = new TopK(k);
        lock.readLock().lock();
        try {
            for (int i = 0; i < vecs.size(); i++) {
                final long id = ids.get(i);
                if (allow != null && !allow.test(id)) continue;
                top.offer(id, Vec.score(metric, q, vecs.get(i)));
            }
        } finally { lock.readLock().unlock(); }
        return top.drain();
    }

    @Override public int size() { lock.readLock().lock(); try { return vecs.size(); } finally { lock.readLock().unlock(); } }
    @Override public long bytesHeld() { lock.readLock().lock(); try { return (long) vecs.size() * (dim * 4L + 16 + 8 + 48); } finally { lock.readLock().unlock(); } }
}
