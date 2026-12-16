#!/usr/bin/env python3
"""Render the four-tile UxPhotos icon from an original 256-unit design."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

root = Path(__file__).resolve().parents[1]
master = root / 'assets' / 'brand'
master.mkdir(exist_ok=True)
output = root / 'packaging' / 'webos'
tiles = (
    (9, 9, '#5ec7f5', '#2454be', '#effaff'),
    (134, 9, '#ffdc6b', '#dfa52b', '#fff3c4'),
    (9, 134, '#a3df81', '#258058', '#f1fad7'),
    (134, 134, '#bda2f2', '#6546b2', '#f4e9ff'),
)
mountains = [(16,87),(48,41),(62,62),(78,45),(104,87)]
ridge = [(16,87),(37,60),(51,73),(62,62),(78,45),(104,87)]
shapes = (
    '<path d="M16 87 48 41 62 62 78 45 104 87Z"/><path fill="#a4dcfa" d="M16 87 37 60 51 73 62 62 78 45 104 87Z"/>',
    '<circle cx="56" cy="49" r="24"/><path stroke="currentColor" stroke-width="6" stroke-linecap="round" d="M29 79h54M41 91h30"/>',
    '<path d="M27 81Q20 37 85 25Q91 87 38 86L27 97 23 93 66 50Z"/>',
    '<path d="M72 22a34 34 0 1 0 24 61A34 34 0 0 1 72 22Z"/><path d="M84 26l3 7 8 3-8 3-3 7-3-7-8-3 8-3Z"/>',
)
svg = ['<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">', '<defs>']
for i, (_, _, hi, lo, _) in enumerate(tiles):
    svg.append(f'<linearGradient id="tile{i}" x2="0%" y2="100%"><stop stop-color="{hi}"/><stop offset="1" stop-color="{lo}"/></linearGradient>')
svg.append('</defs>')
for i, (x, y, _, _, ink) in enumerate(tiles):
    svg.append(f'<g transform="translate({x} {y})" fill="{ink}" color="{ink}"><rect width="113" height="113" rx="25" fill="url(#tile{i})"/>{shapes[i]}</g>')
svg.append('</svg>')
(master / 'uxphotos.svg').write_text('\n'.join(svg)+'\n', encoding='utf-8')

scale = 4
im = Image.new('RGBA', (256*scale, 256*scale))
def point(value):
    return tuple(round(v*scale) for v in value)

for i, (x, y, high, low, ink) in enumerate(tiles):
    tile = Image.new('RGBA', (113*scale,113*scale))
    draw = ImageDraw.Draw(tile)
    stops = [tuple(bytes.fromhex(c[1:])) for c in (high, low)]
    for row in range(tile.height):
        t = row/(tile.height-1)
        color = tuple(round(a+(b-a)*t) for a,b in zip(*stops))
        draw.line((0,row,tile.width,row),fill=color)
    if i == 0:
        draw.polygon([point(p) for p in mountains],fill=ink)
        draw.polygon([point(p) for p in ridge],fill='#a4dcfa')
    elif i == 1:
        draw.ellipse(point((32,25,80,73)),fill=ink)
        for ax, ay, bx in ((29,79,83),(41,91,71)):
            draw.rounded_rectangle(point((ax-3,ay-3,bx+3,ay+3)),radius=12,fill=ink)
    elif i == 2:
        def curve(start, control, end):
            return [tuple((1-t)**2*a+2*(1-t)*t*b+t**2*c for a,b,c in zip(start,control,end)) for t in (j/40 for j in range(41))]
        leaf = [*curve((27,81),(20,37),(85,25)), *curve((85,25),(91,87),(38,86)), (27,97),(23,93),(66,50)]
        draw.polygon([point(p) for p in leaf],fill=ink)
    else:
        moon = Image.new('RGBA', tile.size)
        d = ImageDraw.Draw(moon)
        d.ellipse(point((24,20,94,90)),fill=ink)
        d.ellipse(point((54,11,117,75)),fill=(0,0,0,0))
        d.polygon([point(p) for p in ((84,26),(87,33),(95,36),(87,39),(84,46),(81,39),(73,36),(81,33))],fill=ink)
        tile.alpha_composite(moon)
    mask = Image.new('L',tile.size)
    ImageDraw.Draw(mask).rounded_rectangle((0,0,tile.width-1,tile.height-1),radius=25*scale,fill=255)
    tile.putalpha(mask)
    im.alpha_composite(tile,point((x,y)))

for name, size in [('icon.png',80),('largeIcon.png',256)]:
    im.resize((size,size),Image.Resampling.LANCZOS).save(output/name)
im.resize((256,256),Image.Resampling.LANCZOS).save(master/'uxphotos.ico',sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])
splash = Image.new('RGB',(1920,1080),'#101319')
logo = im.resize((116,116),Image.Resampling.LANCZOS)
splash.paste(logo,(902,365),logo)
draw = ImageDraw.Draw(splash)
font = ImageFont.truetype(root/'assets/fonts/DM-Sans.ttf',72)
left = (1920 - font.getlength('UxPhotos'))/2
draw.text((left,520),'Ux',font=font,fill='#f5f5f7')
draw.text((left+font.getlength('Ux'),520),'Photos',font=font,fill='#dfa52b')
font = ImageFont.truetype(root/'assets/fonts/DM-Sans.ttf',31)
draw.text((960,629),'Native photo client',font=font,fill='#b4b5bc',anchor='mt')
splash.save(output/'splash.png')
