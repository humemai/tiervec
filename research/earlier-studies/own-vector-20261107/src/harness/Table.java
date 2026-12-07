package com.humemai.vec.harness;

import java.io.IOException;
import java.nio.file.*;
import java.util.*;
import java.util.stream.Collectors;
import java.util.stream.Stream;

/** Reads every *.jsonl in a directory and writes a markdown comparison: recall rows (recall, latency, build, memory), then mixed rows, then build rows. One line per measurement, in file order. */
final class Table {
    private Table() {}

    static void run(Path dir, String out) throws IOException {
        final List<Map<String, String>> rows = new ArrayList<>();
        try (Stream<Path> s = Files.list(dir)) {
            for (final Path f : s.filter(p -> p.toString().endsWith(".jsonl")).sorted().collect(Collectors.toList()))
                for (final String l : Files.readAllLines(f)) if (l.startsWith("{")) rows.add(Json.parse(l));
        }
        final StringBuilder sb = new StringBuilder();
        final LinkedHashSet<String> machines = new LinkedHashSet<>();
        for (final Map<String, String> r : rows) if (r.get("cmd").equals("header")) machines.add(r.get("cpu") + " (" + r.get("isa") + ")");
        sb.append("Machine: ").append(String.join("; ", machines)).append("\n\n");
        for (final Map<String, String> r : rows) if (r.get("cmd").equals("note") || r.get("cmd").equals("skip"))
            sb.append("- ").append(r.get("cmd").equals("skip") ? "SKIPPED " : "note ").append(r.get("index")).append(" (").append(r.get("dataset")).append("): ").append(r.get("text")).append("\n");
        sb.append("\n");
        final TreeSet<String> groups = new TreeSet<>();
        for (final Map<String, String> r : rows) if (r.get("dataset") != null && !r.get("cmd").equals("gt") && !r.get("cmd").equals("note") && !r.get("cmd").equals("skip")) groups.add(r.get("dataset") + " n=" + r.get("n"));
        for (final String g : groups) {
            sb.append("### ").append(g).append("\n\n");
            final List<Map<String, String>> in = rows.stream().filter(r -> r.get("dataset") != null && !r.get("cmd").equals("gt") && !"true".equals(r.get("yardstick")) && g.equals(r.get("dataset") + " n=" + r.get("n"))).collect(Collectors.toList());
            final List<Map<String, String>> yard = rows.stream().filter(r -> "true".equals(r.get("yardstick")) && g.equals(r.get("dataset") + " n=" + r.get("n"))).collect(Collectors.toList());
            if (!yard.isEmpty()) {
                // placed after the ArcadeDB rows below: collected here, appended at the end of the group
            }
            final List<Map<String, String>> rec = in.stream().filter(r -> r.get("cmd").equals("recall")).collect(Collectors.toList());
            if (!rec.isEmpty()) {
                sb.append("| index | parameters | search param | recall@10 | p50 us | p99 us | build s | held MB | heap delta MB |\n|---|---|---|---:|---:|---:|---:|---:|---:|\n");
                for (final Map<String, String> r : rec)
                    sb.append(String.format("| %s | %s | %s | %.4f | %.1f | %.1f | %.1f | %.1f | %.1f |\n", r.get("index"), r.get("ctor").isEmpty() ? "default" : r.get("ctor"),
                        r.get("sweep_key").isEmpty() ? r.get("set") : r.get("sweep_key") + "=" + r.get("sweep_val"), d(r, "recall10"), d(r, "p50_us"), d(r, "p99_us"), d(r, "build_s"), d(r, "bytes_held_mb"), d(r, "heap_delta_mb")));
                sb.append("\n");
            }
            final List<Map<String, String>> mx = in.stream().filter(r -> r.get("cmd").equals("mixed")).collect(Collectors.toList());
            if (!mx.isEmpty()) {
                sb.append("Mixed (1 insert then 4 queries per turn)\n\n| index | parameters | turns | q p50 us | q p99 us | insert p50 us | insert p99 us | fresh hit rate | build s |\n|---|---|---:|---:|---:|---:|---:|---:|---:|\n");
                for (final Map<String, String> r : mx) {
                    final String par = (r.get("ctor") + " " + r.get("set")).trim();
                    sb.append(String.format("| %s | %s | %s | %.1f | %.1f | %.1f | %.1f | %.3f | %.1f |\n", r.get("index"), par.isEmpty() ? "default" : par, r.get("turns"),
                        d(r, "q_p50_us"), d(r, "q_p99_us"), d(r, "ins_p50_us"), d(r, "ins_p99_us"), d(r, "fresh_hit_rate"), d(r, "build_s")));
                }
                sb.append("\n");
            }
            final List<Map<String, String>> bd = in.stream().filter(r -> r.get("cmd").equals("build")).collect(Collectors.toList());
            if (!bd.isEmpty()) {
                sb.append("Build\n\n| index | parameters | add s | build s | inserts/s | held MB | heap after GC MB | heap delta MB | RSS MB |\n|---|---|---:|---:|---:|---:|---:|---:|---:|\n");
                for (final Map<String, String> r : bd)
                    sb.append(String.format("| %s | %s | %.2f | %.2f | %.0f | %.1f | %.1f | %.1f | %.1f |\n", r.get("index"), r.get("ctor").isEmpty() ? "default" : r.get("ctor"), d(r, "add_s"), d(r, "build_s"), d(r, "insert_per_s"), d(r, "bytes_held_mb"),
                        d(r, "heap_after_gc_mb"), d(r, "heap_delta_mb"), d(r, "rss_mb")));
                sb.append("\n");
            }
            if (!yard.isEmpty()) {
                sb.append("YARDSTICK: C++ or Rust library via Python, not an ArcadeDB path (single thread where the API allows, RSS delta after gc, see yardstick.py)\n\n| library | parameters | search param | recall@10 | p50 us | p99 us | build s | RSS delta MB |\n|---|---|---|---:|---:|---:|---:|---:|\n");
                for (final Map<String, String> r : yard)
                    sb.append(String.format("| %s | %s | %s | %.4f | %.1f | %.1f | %.1f | %.1f |\n", r.get("index"), r.get("ctor").isEmpty() ? "default" : r.get("ctor"),
                        r.get("sweep_key").isEmpty() ? "-" : r.get("sweep_key") + "=" + r.get("sweep_val"), d(r, "recall10"), d(r, "p50_us"), d(r, "p99_us"), d(r, "build_s"), d(r, "rss_delta_mb")));
                sb.append("\n");
            }
        }
        final String md = sb.toString();
        System.out.print(md);
        if (out != null) {
            final Path o = Paths.get(out);
            final Path t = o.resolveSibling(o.getFileName() + ".tmp");
            Files.writeString(t, md);
            Files.move(t, o, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        }
    }

    private static double d(Map<String, String> r, String k) { final String v = r.get(k); return v == null || v.equals("null") ? Double.NaN : Double.parseDouble(v); }
}
