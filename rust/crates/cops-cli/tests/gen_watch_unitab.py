"""Python unicodedata'dan watch.char_width tablolarını üretir: python3 -B gen_watch_unitab.py > src/watch/unitab.rs"""
import sys, unicodedata as u
def ranges(pred):
    out, start, prev = [], None, None
    for o in range(0x110000):
        if 0xD800 <= o <= 0xDFFF:
            ok = False
        else:
            ch = chr(o)
            ok = pred(ch, o)
        if ok and start is None: start = o
        if not ok and start is not None: out.append((start, o - 1)); start = None
    if start is not None: out.append((start, 0x10FFFF))
    return out
zero = ranges(lambda ch, o: o >= 32 and o != 127 and (u.combining(ch) or u.category(ch) in ("Mn", "Me", "Cf")))
wide = ranges(lambda ch, o: o >= 32 and o != 127 and not (u.combining(ch) or u.category(ch) in ("Mn", "Me", "Cf")) and u.east_asian_width(ch) in ("W", "F"))
print(f"//! Üretildi: tests/gen_watch_unitab.py (Python unicodedata {u.unidata_version}). Elle düzenleme.")
for name, r in (("ZERO", zero), ("WIDE", wide)):
    print(f"pub const {name}: [(u32, u32); {len(r)}] = [")
    for a, b in r: print(f"    (0x{a:x}, 0x{b:x}),")
    print("];")
