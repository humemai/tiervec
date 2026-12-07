package com.humemai.vec.harness;

import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Index factories by name. To add an index: add a line to REG, or pass --index with a fully qualified class name (contains a '.'): the class is built by reflection.
 * Reflective construction tries the constructors (int dim, Metric, Map<String,String> params), then (int dim, Metric); params that the constructor did not take are applied
 * through public setters (set<Name>(int|long|float|double|boolean|String), or <name>(...)). Sweeps use the same setter path (efSearch -> setEfSearch(int)).
 * Before searching, the runner calls a public no-argument build() when the class has one (batch build / seal); nothing else is called.
 */
public final class Registry {
    public interface Factory { VecIndex create(int dim, Metric m, Map<String, String> p) throws Exception; }

    static final Map<String, Factory> REG = new LinkedHashMap<>();
    static {
        REG.put("brute", (d, m, p) -> new BruteForceIndex(d, m));
        REG.put("jvector", (d, m, p) -> new JvectorIndex(d, m, p));
        REG.put("flat", TierShims::flat);
        REG.put("graph", TierShims::graph);
        REG.put("ivf", TierShims::ivf);
        REG.put("tier", TierShims::tier);
    }

    private Registry() {}

    public static VecIndex create(String name, int dim, Metric m, Map<String, String> p) throws Exception {
        final Factory f = REG.get(name);
        if (f != null) return f.create(dim, m, p);
        if (name.contains(".")) return reflect(name, dim, m, p);
        throw new IllegalArgumentException("unknown index " + name + "; registered: " + REG.keySet() + " or a fully qualified class name");
    }

    static VecIndex reflect(String cls, int dim, Metric m, Map<String, String> p) throws Exception {
        final Class<?> c;
        try { c = Class.forName(cls); } catch (ClassNotFoundException e) { throw new IllegalStateException(cls + " is not on the classpath (is its src dir compiled? see build.sh)"); }
        VecIndex idx = null; boolean tookMap = false;
        try { final Constructor<?> k = c.getConstructor(int.class, Metric.class, Map.class); idx = (VecIndex) k.newInstance(dim, m, p); tookMap = true; } catch (NoSuchMethodException ignored) { }
        if (idx == null) {
            try { idx = (VecIndex) c.getConstructor(int.class, Metric.class).newInstance(dim, m); }
            catch (NoSuchMethodException e) { throw new IllegalStateException(cls + ": no constructor (int, Metric, Map) or (int, Metric); extend Registry.REG for another shape"); }
        }
        if (!tookMap) for (final Map.Entry<String, String> e : p.entrySet()) if (!setParam(idx, e.getKey(), e.getValue())) System.err.println("WARN param not applied (no setter): " + e.getKey() + " on " + cls);
        return idx;
    }

    /** apply name=value through set<Name> or <name>; true when a method was found */
    public static boolean setParam(Object o, String name, String value) throws Exception {
        final String cap = Character.toUpperCase(name.charAt(0)) + name.substring(1);
        for (final Method me : o.getClass().getMethods()) {
            if (me.getParameterCount() != 1 || !(me.getName().equals("set" + cap) || me.getName().equals(name))) continue;
            final Class<?> t = me.getParameterTypes()[0];
            if (t == int.class) me.invoke(o, Integer.parseInt(value));
            else if (t == long.class) me.invoke(o, Long.parseLong(value));
            else if (t == float.class) me.invoke(o, Float.parseFloat(value));
            else if (t == double.class) me.invoke(o, Double.parseDouble(value));
            else if (t == boolean.class) me.invoke(o, Boolean.parseBoolean(value));
            else if (t == String.class) me.invoke(o, value);
            else continue;
            return true;
        }
        return false;
    }

    /** call build() when present */
    public static boolean build(Object o) throws Exception {
        for (final String n : new String[] {"build", "train"}) { try { o.getClass().getMethod(n).invoke(o); return true; } catch (NoSuchMethodException e) { /* next name */ } }
        return false;
    }
}
