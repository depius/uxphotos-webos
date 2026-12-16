#!/usr/bin/env python3
"""Recreate the supplied Buy Me a Coffee marks with Pillow and fonttools."""

from pathlib import Path

from fontTools.svgLib.path import parse_path
from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[1] / "assets" / "brand"
YELLOW = "#ffdd00"
INK = {"light": "#100e21", "dark": "#f5f2ee"}

# Cup contour, lid ribbon, and the lid's characteristic open curl.
CUP = (
    "M381 301 C386 360 400 480 407 547 C414 589 443 603 493 603 "
    "L525 603 C574 603 604 590 611 549 L638 269",
    "M359 178 C412 181 474 207 640 181 C673 173 684 193 685 218 "
    "C686 241 675 250 641 253 C527 269 421 266 358 250 "
    "C335 246 329 234 336 207 C340 186 347 178 359 178 Z",
    "M639 176 C636 158 632 126 628 111 C618 84 552 79 494 81 "
    "C420 81 374 96 375 109 C377 126 473 140 581 128",
)
BODY = (
    "M390 277 L634 265 L607 544 C603 578 581 589 532 591 L482 591 "
    "C434 590 422 572 417 542 Z"
)
PAPER = (
    "M395 337 C475 362 525 312 575 309 C597 306 613 311 629 320 "
    "L607 544 C603 578 581 589 532 591 L482 591 C434 590 422 572 417 542 Z"
)
COFFEE = (
    "M408 312 C481 329 529 274 590 280 C602 281 611 283 619 287 "
    "L596 467 C591 499 575 510 542 511 L486 511 "
    "C457 511 441 498 437 471 Z"
)
# One continuous stroke or group of strokes per handwritten letter.
LETTERING = (
    "M278 735 C280 705 285 661 288 630 M287 642 C303 629 328 633 337 646 "
    "C346 664 321 680 286 684 C323 678 348 690 346 709 C344 729 311 742 279 733",
    "M374 668 C369 684 355 734 373 738 C395 744 412 696 420 669 "
    "C415 688 400 736 414 737 C432 738 442 698 448 669",
    "M448 669 C444 686 432 726 448 731 C465 741 488 715 502 675 "
    "C488 708 500 768 483 796 C472 813 456 802 461 782 C466 755 486 745 504 734 "
    "C516 726 524 719 531 709",
    "M572 738 C578 714 581 683 574 669 M578 707 C586 681 600 664 613 669 "
    "C632 674 625 708 622 730 C628 699 645 663 657 667 "
    "C675 670 671 695 667 712 C663 732 672 741 682 739 C695 737 704 720 710 709",
    "M704 711 C723 706 738 686 736 673 C733 653 717 665 707 685 "
    "C694 712 698 734 714 742 C733 750 750 731 758 708",
    "M321 843 C310 826 297 837 286 850 C271 868 265 897 280 904 "
    "C299 913 315 882 324 843 C318 871 309 902 325 908 C339 913 350 893 356 874",
    "M432 860 C439 832 420 828 407 847 C391 867 386 899 402 905 "
    "C419 911 439 894 454 870",
    "M497 837 C482 830 465 846 459 866 C450 890 463 906 478 906 "
    "C498 906 517 879 518 854 C519 835 504 830 494 841 C475 863 492 887 516 888",
    "M514 888 C540 886 546 837 548 800 C541 844 530 923 538 949 "
    "C545 977 568 968 568 939 C570 919 559 905 545 902 C565 900 594 884 601 850",
    "M597 800 C596 829 575 925 590 954 C604 975 621 956 618 935 "
    "C614 914 603 903 592 900 C611 897 631 885 644 868",
    "M638 881 C657 878 678 852 674 838 C670 820 650 846 641 863 "
    "C628 892 640 914 660 909 C674 906 690 889 695 879",
    "M693 881 C716 873 735 847 730 836 C724 821 706 841 697 865 "
    "C688 887 690 907 707 912 C728 918 743 897 753 879",
)


class PathDrawer:
    """Sample the source paths into a supersampled Pillow canvas."""

    def __init__(self, path, transform):
        self.contours = []
        self.transform = transform
        parse_path(path, self)

    def moveTo(self, point):
        self.contours.append([])
        self.lineTo(point)

    def lineTo(self, point):
        self.current = point
        self.contours[-1].append(self.transform(*point))

    def curveTo(self, a, b, end):
        start = self.current
        for step in range(1, 25):
            t = step / 24
            u = 1 - t
            self.lineTo(tuple(
                u**3 * p + 3 * u**2 * t * q + 3 * u * t**2 * r + t**3 * s
                for p, q, r, s in zip(start, a, b, end)
            ))

    def closePath(self):
        self.contours[-1].append(self.contours[-1][0])

    def endPath(self):
        pass


def render(full, theme):
    width, height = (320, 384) if full else (144, 208)
    sample = 4
    scale = width * sample / (540 if full else 410)
    canvas = Image.new("RGBA", (width * sample, height * sample))
    draw = ImageDraw.Draw(canvas)

    def paint(path, color, size=0, zoom=1, shift=(0, 0)):
        def place(x, y):
            return ((x * zoom + shift[0]) * scale, (y * zoom + shift[1]) * scale)

        for contour in PathDrawer(path, place).contours:
            if size == 0:
                draw.polygon(contour, fill=color)
            else:
                pixels = round(size * zoom * scale)
                draw.line(contour, fill=color, width=pixels, joint="curve")
                radius = (pixels - 1) / 2
                for x, y in (contour[0], contour[-1]):
                    draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=color)

    cup = dict(zoom=0.52, shift=(5, -24)) if full else dict(shift=(-304, -52))
    ink = INK[theme]
    if full:
        paint(BODY, YELLOW, **cup)
        paint(PAPER, "#ffffff" if theme == "light" else "#303042", **cup)
    else:
        paint(COFFEE, YELLOW, **cup)
    for path in CUP:
        paint(path, ink, 30, **cup)
    if full:
        for path in LETTERING:
            paint(path, ink, 16, shift=(-241, -346))

    name = "logo" if full else "cup"
    canvas.resize((width, height), Image.Resampling.LANCZOS).save(
        ROOT / f"buy-me-a-coffee-{name}-{theme}.png", optimize=True
    )


if __name__ == "__main__":
    for theme in INK:
        render(True, theme)
        render(False, theme)
