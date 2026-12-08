"""Spike harness (NOT product code): load a KiCad board with SWIG pcbnew, generate placement
variants by legal random perturbation, dump pad geometry + nets as JSON for the Rust router."""
import json, random, sys, os
import pcbnew

MM = 1e6
src, outdir, name = sys.argv[1], sys.argv[2], sys.argv[3]
scales = [0, 1, 2, 3, 5, 8, 12, 18, 26, 40]      # max displacement in mm (0 = original)
os.makedirs(outdir, exist_ok=True)

def dump(board, tag):
    bb = board.GetBoardEdgesBoundingBox()
    nets = {}
    holes = []
    for p in board.GetPads():
        r = p.GetBoundingBox()
        ls = p.GetLayerSet()
        th = p.GetDrillSize().x > 0 and ls.Contains(pcbnew.F_Cu) and ls.Contains(pcbnew.B_Cu)
        rec = dict(x0=r.GetLeft() / MM, y0=r.GetTop() / MM, x1=r.GetRight() / MM, y1=r.GetBottom() / MM,
                   th=bool(th), f=bool(ls.Contains(pcbnew.F_Cu)), b=bool(ls.Contains(pcbnew.B_Cu)))
        code = p.GetNetCode()
        if code <= 0 or not p.GetNetname():
            holes.append(rec)           # NPTH / unconnected pads are plain obstacles
        else:
            nets.setdefault(code, []).append(rec)
    d = dict(name=name, tag=tag,
             outline=[bb.GetLeft() / MM, bb.GetTop() / MM, bb.GetRight() / MM, bb.GetBottom() / MM],
             nets=[v for v in nets.values() if len(v) >= 2],
             obstacles=holes + [q for v in nets.values() if len(v) < 2 for q in v])
    return d

def overlaps(a, b, gap):
    return not (a.GetRight() + gap < b.GetLeft() or b.GetRight() + gap < a.GetLeft() or
                a.GetBottom() + gap < b.GetTop() or b.GetBottom() + gap < a.GetTop())

for vi, scale in enumerate(scales):
    board = pcbnew.LoadBoard(src)
    random.seed(1000 + vi)
    allfps = list(board.GetFootprints())
    fps = [f for f in allfps if not f.IsLocked()]
    out = board.GetBoardEdgesBoundingBox()
    moved = 0
    if scale > 0:
        random.shuffle(fps)
        for f in fps:
            if random.random() > 0.6:
                continue
            old_pos, old_rot = f.GetPosition(), f.GetOrientationDegrees()
            for _try in range(12):
                f.SetPosition(pcbnew.VECTOR2I(old_pos.x + int(random.uniform(-scale, scale) * MM),
                                              old_pos.y + int(random.uniform(-scale, scale) * MM)))
                if random.random() < 0.3:
                    f.SetOrientationDegrees(old_rot + 90 * random.choice([1, 2, 3]))
                else:
                    f.SetOrientationDegrees(old_rot)
                bb = f.GetBoundingBox(False)
                inside = (bb.GetLeft() >= out.GetLeft() and bb.GetRight() <= out.GetRight() and
                          bb.GetTop() >= out.GetTop() and bb.GetBottom() <= out.GetBottom())
                if inside and not any(o is not f and overlaps(bb, o.GetBoundingBox(False), int(0.2 * MM)) for o in allfps):
                    moved += 1
                    break
                f.SetPosition(old_pos); f.SetOrientationDegrees(old_rot)
    d = dump(board, "s%d" % scale)
    d["scale_mm"] = scale
    d["moved"] = moved
    with open(os.path.join(outdir, "%s_v%02d.json" % (name, vi)), "w") as fh:
        json.dump(d, fh)
    print(name, "variant", vi, "scale", scale, "moved", moved, "nets", len(d["nets"]), file=sys.stderr)
