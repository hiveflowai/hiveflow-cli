#!/usr/bin/env python3
"""Compara bash vs rust de un caso tras normalizar lo no determinista
(fechas, latencias, `now` en latidos/comentarios) y archivos extra en $HOME."""
import json, re, sys, os, difflib
out, extra = sys.argv[1], sys.argv[2:]
TS = re.compile(r"\d{4}-\d\d-\d\d[ T]\d\d:\d\d:\d\d([+-]\d\d:\d\d)?")
def norm_text(s, d):
    s = s.replace(d, "<DIR>")
    s = TS.sub("<TS>", s)
    s = re.sub(r"127\.0\.0\.1:\d+", "127.0.0.1:PORT", s)
    s = re.sub(r"\b\d{3} \d+\.\d+s\b", lambda m: m.group(0).split()[0] + " <T>s", s)
    s = re.sub(r"run-\d{8}-\d{6}", "run-<ID>", s)
    return s
def norm_json(v):
    if isinstance(v, dict):
        r = {}
        for k, x in v.items():
            if k in ("at", "autoLastRun", "createdAt") and isinstance(x, (int, float)): x = 0
            elif k == "id" and isinstance(x, str) and re.match(r"^c-\d", x): x = "c-<now>"
            elif k == "ts" and isinstance(x, str): x = "<TS>"
            else: x = norm_json(x)
            r[k] = x
        return r
    if isinstance(v, list): return [norm_json(x) for x in v]
    return v
def read(impl, f):
    d = os.path.join(out, impl); p = os.path.join(d, f)
    if not os.path.exists(p): return "<missing>\n"
    s = open(p, encoding="utf-8", errors="replace").read()
    if f == "requests":
        lines = []
        for l in s.splitlines():
            r = norm_json(json.loads(l)); lines.append(norm_text(json.dumps(r, sort_keys=True, ensure_ascii=False), d))
        return "\n".join(lines) + "\n"
    if f.endswith(".jsonl"):
        return "\n".join(norm_text(json.dumps(norm_json(json.loads(l)), sort_keys=True, ensure_ascii=False), d) for l in s.splitlines() if l.strip()) + "\n"
    return norm_text(s, d)
fail = 0
for f in ["rc", "stdout", "requests"] + extra:
    a, b = read("bash", f), read("rust", f)
    if a != b:
        fail = 1
        diff = "".join(difflib.unified_diff(a.splitlines(True), b.splitlines(True), "bash/" + f, "rust/" + f))
        open(os.path.join(out, os.path.basename(f) + ".ndiff"), "w").write(diff)
        print(f"    {f} differs ({out}/{os.path.basename(f)}.ndiff)")
sys.exit(fail)
