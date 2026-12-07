package com.humemai.vec.harness;

import java.util.LinkedHashMap;
import java.util.Map;

/** Flat one-line JSON rows: writer for ordered key/values and a reader for rows of exactly that shape (string, number, boolean values, no nesting). */
public final class Json {
    private Json() {}

    public static String row(Object... kv) {
        final StringBuilder sb = new StringBuilder("{");
        for (int i = 0; i < kv.length; i += 2) {
            if (i > 0) sb.append(',');
            sb.append('"').append(kv[i]).append("\":");
            final Object v = kv[i + 1];
            if (v instanceof String) sb.append('"').append(((String) v).replace("\\", "\\\\").replace("\"", "\\\"")).append('"');
            else if (v instanceof Double || v instanceof Float) { final double d = ((Number) v).doubleValue(); sb.append(Double.isFinite(d) ? String.valueOf(Math.round(d * 1e4) / 1e4) : "null"); }
            else sb.append(v);
        }
        return sb.append('}').toString();
    }

    public static Map<String, String> parse(String line) {
        final Map<String, String> m = new LinkedHashMap<>();
        int i = line.indexOf('{') + 1;
        final int n = line.length();
        while (i < n) {
            while (i < n && (line.charAt(i) == ',' || line.charAt(i) == ' ')) i++;
            if (i >= n || line.charAt(i) == '}') break;
            final int ke = line.indexOf('"', i + 1);
            final String key = line.substring(i + 1, ke);
            i = line.indexOf(':', ke) + 1;
            final String val;
            if (line.charAt(i) == '"') {
                final StringBuilder sb = new StringBuilder(); i++;
                while (line.charAt(i) != '"') { if (line.charAt(i) == '\\') i++; sb.append(line.charAt(i)); i++; }
                i++; val = sb.toString();
            } else {
                int e = i; while (e < n && line.charAt(e) != ',' && line.charAt(e) != '}') e++;
                val = line.substring(i, e).trim(); i = e;
            }
            m.put(key, val);
        }
        return m;
    }
}
