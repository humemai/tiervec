package humemai.bakeoff.jvector;

import java.util.LinkedHashMap;
import java.util.Map;

/** A minimal JSON object reader for the adapter's `params` (flat or nested objects, numbers, strings, booleans, null). Throws IllegalArgumentException. */
final class Json {
    private final String s;
    private int i;

    private Json(String s) { this.s = s; }

    static Map<String, Object> parseObject(String text) {
        Json j = new Json(text == null || text.isBlank() ? "{}" : text);
        j.ws();
        Object v = j.value();
        j.ws();
        if (j.i != j.s.length() || !(v instanceof Map)) throw new IllegalArgumentException("params is not one JSON object");
        @SuppressWarnings("unchecked") Map<String, Object> m = (Map<String, Object>) v;
        return m;
    }

    private void ws() { while (i < s.length() && Character.isWhitespace(s.charAt(i))) i++; }
    private char peek() { if (i >= s.length()) throw new IllegalArgumentException("unexpected end of JSON"); return s.charAt(i); }
    private void expect(char c) { if (peek() != c) throw new IllegalArgumentException("JSON: expected '" + c + "' at " + i); i++; }

    private Object value() {
        char c = peek();
        if (c == '{') {
            i++;
            Map<String, Object> m = new LinkedHashMap<>();
            ws();
            if (peek() == '}') { i++; return m; }
            while (true) {
                ws();
                String k = string();
                ws();
                expect(':');
                ws();
                m.put(k, value());
                ws();
                if (peek() == ',') { i++; continue; }
                expect('}');
                return m;
            }
        }
        if (c == '[') {
            i++;
            java.util.List<Object> l = new java.util.ArrayList<>();
            ws();
            if (peek() == ']') { i++; return l; }
            while (true) {
                ws();
                l.add(value());
                ws();
                if (peek() == ',') { i++; continue; }
                expect(']');
                return l;
            }
        }
        if (c == '"') return string();
        if (s.startsWith("true", i)) { i += 4; return Boolean.TRUE; }
        if (s.startsWith("false", i)) { i += 5; return Boolean.FALSE; }
        if (s.startsWith("null", i)) { i += 4; return null; }
        int st = i;
        while (i < s.length() && "+-0123456789.eE".indexOf(s.charAt(i)) >= 0) i++;
        if (st == i) throw new IllegalArgumentException("JSON: unexpected character at " + i);
        try { return Double.parseDouble(s.substring(st, i)); } catch (NumberFormatException e) { throw new IllegalArgumentException("JSON: bad number at " + st); }
    }

    private String string() {
        expect('"');
        StringBuilder b = new StringBuilder();
        while (true) {
            char c = peek();
            i++;
            if (c == '"') return b.toString();
            if (c == '\\') {
                char n = peek();
                i++;
                switch (n) {
                    case 'n' -> b.append('\n');
                    case 'r' -> b.append('\r');
                    case 'b' -> b.append('\b');
                    case 'f' -> b.append('\f');
                    case 't' -> b.append('\t');
                    case 'u' -> { b.append((char) Integer.parseInt(s.substring(i, i + 4), 16)); i += 4; }
                    default -> b.append(n);
                }
            } else b.append(c);
        }
    }
}
