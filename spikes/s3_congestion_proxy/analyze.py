import json, glob, os, sys
import numpy as np
from scipy.stats import spearmanr

PITCH = 0.4
boards = ["sonde", "pic", "hier", "stickhub", "mixer", "interf"]

def rudy(data, bw, bh, bin_mm):
    ox, oy = data["outline"][0], data["outline"][1]
    m = np.zeros((bh, bw))
    for net in data["nets"]:
        cx = [(p["x0"] + p["x1"]) / 2 for p in net]; cy = [(p["y0"] + p["y1"]) / 2 for p in net]
        x0, x1, y0, y1 = min(cx), max(cx), min(cy), max(cy)
        w, h = max(x1 - x0, 1.0), max(y1 - y0, 1.0)          # clamp tiny boxes to 1 mm
        x1 = x0 + w; y1 = y0 + h
        dens = (w + h) / (w * h)                              # mm of wire per mm^2
        for j in range(max(int((y0 - oy) // bin_mm), 0), min(int((y1 - oy) // bin_mm) + 1, bh)):
            by0, by1 = oy + j * bin_mm, oy + (j + 1) * bin_mm
            oyl = max(0.0, min(by1, y1) - max(by0, y0))
            if oyl == 0: continue
            for i in range(max(int((x0 - ox) // bin_mm), 0), min(int((x1 - ox) // bin_mm) + 1, bw)):
                bx0, bx1 = ox + i * bin_mm, ox + (i + 1) * bin_mm
                oxl = max(0.0, min(bx1, x1) - max(bx0, x0))
                m[j, i] += dens * oxl * oyl                   # predicted wire length (mm) in bin
    return m

def hpwl(data):
    t = 0.0
    for net in data["nets"]:
        cx = [(p["x0"] + p["x1"]) / 2 for p in net]; cy = [(p["y0"] + p["y1"]) / 2 for p in net]
        t += (max(cx) - min(cx)) + (max(cy) - min(cy))
    return t

rows = []
for b in boards:
    for vi in range(10):
        data = json.load(open("data/%s_v%02d.json" % (b, vi)))
        res = json.load(open("results/%s_v%02d.json" % (b, vi)))
        bw, bh, bm = res["bw"], res["bh"], res["bin_mm"]
        R = rudy(data, bw, bh, bm)
        cap = np.array(res["cap"], float).reshape(bh, bw) * PITCH      # free track length (mm) per bin, 2 layers
        d0 = np.array(res["demand0"], float).reshape(bh, bw) * PITCH    # routed length per bin, iteration 0
        valid = cap > 0.25 * bm * bm / PITCH * 0.1                     # ignore bins that are almost fully blocked
        binrho = spearmanr(R[valid], d0[valid]).statistic if valid.sum() > 5 else np.nan
        util = np.where(cap > 0, R / np.maximum(cap, 1e-9), 0)
        prox = {f"rudy_ovf_{t}": float(np.sum(np.maximum(0, util - t) * cap)) for t in (0.15, 0.25, 0.4)}
        prox["rudy_max_util"] = float(util.max()); prox["rudy_p95"] = float(np.percentile(util[valid], 95))
        rows.append(dict(board=b, v=vi, scale=data["scale_mm"], hpwl=hpwl(data), binrho=binrho, **prox,
                         ovf0=res["overflow_iter0"], unr0=res["unrouted_iter0"], unr=res["unrouted_nets"],
                         ovf=res["overflow_final"], conv=res["converged"], wl=res["wirelen_mm"], vias=res["vias"], ms=res["ms"]))

print("== A. per-bin agreement within a placement (Spearman, RUDY vs routed demand, iteration 0) ==")
for b in boards:
    r = [x["binrho"] for x in rows if x["board"] == b]
    print("  %-9s mean %.2f  min %.2f  max %.2f" % (b, np.nanmean(r), np.nanmin(r), np.nanmax(r)))

outcomes = ["ovf0", "unr", "wl"]
proxies = ["hpwl", "rudy_ovf_0.15", "rudy_ovf_0.25", "rudy_ovf_0.4", "rudy_p95", "rudy_max_util"]
print("\n== B. ranking placements of the same board: Spearman(proxy, router outcome), per board ==")
print("  %-9s %-14s" % ("board", "proxy") + "".join("%-10s" % o for o in outcomes))
pooled = {(p, o): [] for p in proxies for o in outcomes}
for b in boards:
    rs = [x for x in rows if x["board"] == b]
    for p in proxies:
        line = "  %-9s %-14s" % (b, p)
        for o in outcomes:
            xs = [x[p] for x in rs]; ys = [x[o] for x in rs]
            c = spearmanr(xs, ys).statistic if len(set(ys)) > 1 and len(set(xs)) > 1 else float("nan")
            line += "%-10.2f" % c
            pooled[(p, o)].append(c)
        print(line)
print("\n== C. mean over boards of the per-board Spearman (higher = better ranking of placements) ==")
print("  %-14s" % "proxy" + "".join("%-10s" % o for o in outcomes))
for p in proxies:
    print("  %-14s" % p + "".join("%-10.2f" % np.nanmean(pooled[(p, o)]) for o in outcomes))

print("\n== D. raw table (board, variant, scale mm, hpwl, rudy_ovf_0.25, ovf0, unrouted_final, converged, wl, ms) ==")
for x in rows:
    print("  %-9s v%d s%-3d hpwl %7.0f  rudy %7.1f  ovf0 %4d  unr %2d  conv %-5s wl %7.0f  %5dms" % (x["board"], x["v"], x["scale"], x["hpwl"], x["rudy_ovf_0.25"], x["ovf0"], x["unr"], x["conv"], x["wl"], x["ms"]))
print("\nconverged runs: %d / %d" % (sum(x["conv"] for x in rows), len(rows)))
