"""Render logo Mic Studio dari SVG ke PNG dan ICO (dijalankan manual di Windows).

Butuh Microsoft Edge (render SVG headless) dan Pillow. Hasil di-commit, jadi
build tidak menjalankan skrip ini.

    python -I windows/ui/assets/render_icon.py

Keluaran di folder yang sama:
- micstudio-256.png  ikon jendela Slint
- micstudio.ico      ikon exe (16, 20, 24, 32, 40, 48, 64, 128, 256)
"""

import pathlib
import subprocess
import tempfile

from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
EDGE = pathlib.Path(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
# Ukuran kecil memakai varian tanpa bar EQ agar tetap terbaca.
SMALL_MAX = 32
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]


def render(svg: pathlib.Path, out: pathlib.Path) -> Image.Image:
    with tempfile.TemporaryDirectory() as profile:
        subprocess.run(
            [
                str(EDGE),
                "--headless=new",
                "--disable-gpu",
                "--hide-scrollbars",
                f"--user-data-dir={profile}",
                "--default-background-color=00000000",
                "--window-size=1024,1024",
                f"--screenshot={out}",
                svg.as_uri(),
            ],
            check=True,
            capture_output=True,
            timeout=60,
        )
    return Image.open(out).convert("RGBA")


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        big = render(HERE / "micstudio.svg", tmp / "big.png")
        small = render(HERE / "micstudio-small.svg", tmp / "small.png")
        images = [
            (small if s <= SMALL_MAX else big).resize((s, s), Image.LANCZOS)
            for s in SIZES
        ]
        images[-1].save(HERE / "micstudio-256.png", optimize=True)
        images[-1].save(
            HERE / "micstudio.ico",
            sizes=[(s, s) for s in SIZES],
            append_images=images[:-1],
        )
        # Lembar pratinjau semua ukuran, untuk dicek mata (tidak di-commit).
        sheet = Image.new("RGBA", (sum(SIZES) + 10 * len(SIZES) + 10, 276), "#f2f2f2")
        x = 10
        for img in images:
            sheet.alpha_composite(img, (x, 10))
            x += img.width + 10
        sheet.save(tmp.parent / "micstudio-sheet.png")
        print("lembar pratinjau:", tmp.parent / "micstudio-sheet.png")


if __name__ == "__main__":
    main()
