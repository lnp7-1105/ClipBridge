"""Rebuild the two private UI subsets with fontTools and fonts-noto-cjk."""
from pathlib import Path
import sys
from fontTools import subset
from fontTools.ttLib import TTFont

assets = Path(__file__).resolve().parent
source = Path(sys.argv[1]) if len(sys.argv) > 1 else Path('/usr/share/fonts/opentype/noto')
chars = set(range(32, 127))
for file in [assets / 'clipbridge.rc', *(assets.parent / 'src').glob('*.rs')]:
    chars.update(ord(c) for c in file.read_text() if ord(c) > 127)
for style in ('Regular', 'Bold'):
    font = TTFont(source / f'NotoSansCJK-{style}.ttc', fontNumber=2)
    assert font['name'].getDebugName(1) == 'Noto Sans CJK SC'
    options = subset.Options()
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.layout_features = []
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=chars)
    subsetter.subset(font)
    family = 'ClipBridge Sans'
    ps = 'ClipBridgeSans-' + style
    for record in font['name'].names:
        value = {1: family, 2: style, 3: ps, 4: family + ' ' + style, 6: ps}.get(record.nameID)
        if value:
            record.string = value.encode(record.getEncoding())
    license_text = (assets.parents[1] / 'THIRD-PARTY-NOTICES.txt').read_text().split('ClipBridge Sans (Regular and Bold)')[-1]
    font['name'].setName(license_text.strip(), 13, 3, 1, 0x409)
    cff = font['CFF '].cff
    top = cff.topDictIndex[0]
    cff.fontNames = [ps]
    top.FamilyName, top.FullName = family, family + ' ' + style
    font.save(assets / (ps + '.otf'))
