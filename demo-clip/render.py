"""Replay run.log (real stdout of filtered_search.py, with real per-line timestamps) as demo.mp4."""
import re, subprocess
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).parent
rows = [(float(a), b) for a, b in (l.rstrip("\n").split("\t", 1) for l in (HERE / "run.log").read_text().splitlines())]
W, H, FPS, T0, TAIL = 1920, 1080, 30, 4.0, 14.0
BG, PANEL, FG, DIM, ACC, OK, EDGE = "#0d1117", "#161b22", "#e6edf3", "#7d8590", "#58a6ff", "#3fb950", "#30363d"
mono = lambda s: ImageFont.truetype("C:/Windows/Fonts/consola.ttf", s)
bold = lambda s: ImageFont.truetype("C:/Windows/Fonts/consolab.ttf", s)
F, FS, LH = mono(25), mono(21), 30
CMD = "$ python filtered_search.py"
DUR = T0 + rows[-1][0] + TAIL
MAXL = 26


def num(rx, text):
    m = re.search(rx, text)
    return m.group(1) if m else None


def metrics(shown):
    txt = "\n".join(s for _, s in shown)
    m = []
    if (a := re.search(r"ingested ([\d,]+) rows in ([\d.]+) s\s+\((\d+k) rows/s\)", txt)):
        m += [("rows loaded", a[1]), ("ingest", f"{a[2]} s  ({a[3]} rows/s)")]
    if (a := re.search(r"p50 ([\d.]+) ms\s+p95 ([\d.]+) ms", txt)):
        m.append(("filtered p50 / p95", f"{a[1]} / {a[2]} ms"))
    if (a := re.search(r"rows kept by filter: ([\d,]+) of ([\d,]+)", txt)):
        m.append(("filter keeps", f"{a[1]} of {a[2]} rows"))
    if (a := re.search(r"backend=(\w+) algorithm=(\w+)", txt)):
        m.append(("backend", f"{a[1]} / {a[2]}"))
    if (a := re.search(r"no filter\s+[\d,]+\s+([\d.]+)", txt)):
        m.append(("no-filter p50", f"{a[1]} ms"))
    return m


def draw(t):
    im = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(im)
    d.text((60, 34), "qenlo", font=bold(40), fill=FG)
    d.text((200, 46), "filtered exact vector search, embedded and local", font=FS, fill=DIM)
    d.text((W - 60, 46), "100k x 384 AG News embeddings  |  GPU (wgpu)  |  RTX 4050 Laptop", font=FS, fill=DIM, anchor="ra")
    d.rounded_rectangle((60, 110, 1290, 990), 14, fill=PANEL, outline=EDGE, width=2)
    for i, c in enumerate(("#ff5f56", "#ffbd2e", "#27c93f")):
        d.ellipse((86 + i * 30, 132, 102 + i * 30, 148), fill=c)
    lt = t - T0
    lines = [(CMD[: max(0, int((t - 1.0) * 16))], ACC)] if t >= 1.0 else []
    shown = [(a, s) for a, s in rows if a <= lt]
    for _, s in shown:
        col = (DIM if s.startswith(("metadata", "backend")) else FG)
        if s.startswith("== "):
            col = ACC
        lines.append((s, col))
    lines = lines[-MAXL:]
    y = 180
    for s, col in lines:
        d.text((90, y), s, font=F, fill=col)
        y += LH
    if int(t * 2) % 2 == 0 and lt < rows[-1][0] + 1:
        d.rectangle((92, y + 4, 106, y + 26), fill=FG)
    d.rounded_rectangle((1330, 110, 1860, 990), 14, fill=PANEL, outline=EDGE, width=2)
    d.text((1360, 136), "measured in this run", font=bold(28), fill=FG)
    my = 200
    for label, val in metrics(shown):
        hi = label == "backend"
        d.text((1360, my), label, font=FS, fill=DIM)
        d.text((1360, my + 28), val, font=bold(30), fill=OK if hi else FG)
        my += 92
    d.text((60, 1022), "metadata is synthetic (user_id = row % 8, timestamp = row); latencies include Python call overhead.", font=mono(18), fill=DIM)
    if t < 1.0 or t > DUR - 1.0:
        pass
    return im


def main():
    out = HERE / "qenlo-filtered-search.mp4"
    p = subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS),
                          "-i", "-", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", str(out)],
                         stdin=subprocess.PIPE, creationflags=0x08000000)
    cache = {}
    for i in range(int(DUR * FPS)):
        t = i / FPS
        key = (int(t * 2) % 2, int(max(0, t - 1.0) * 16) if t < 3 else 99, sum(a <= t - T0 for a, _ in rows))
        im = cache.get(key) or draw(t)
        cache = {key: im}
        p.stdin.write(im.tobytes())
    p.stdin.close(); p.wait()
    print(out, f"{DUR:.1f}s")


if __name__ == "__main__":
    main()
