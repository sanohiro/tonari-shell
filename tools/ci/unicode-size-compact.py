"""Experimental Hangul and 16-bit range-span encoding for the 1.13.3 grapheme table."""

from pathlib import Path
import re
import sys

tables = Path(sys.argv[1]) / 'src/tables.rs'
source = tables.read_text()
start = source.index('pub mod grapheme {')
end = source.index('\npub mod ', start + 1)
body = source[start:end]
table = re.compile(r'const grapheme_cat_table: &\[\(char, char, GraphemeCat\)\] = &\[(.*?)\];', re.S)
literal = re.compile(r"\('\\u\{([0-9a-f]+)\}',\s*'\\u\{([0-9a-f]+)\}',\s*(GC_\w+)\)")
rows = [(int(lo,16), int(hi,16), cat) for lo,hi,cat in literal.findall(table.search(body)[1])]
assert len(rows) == 1618
hangul = [(i,lo,hi,cat) for i,(lo,hi,cat) in enumerate(rows) if 0xac00 <= lo <= 0xd7a3]
for _,lo,hi,cat in hangul:
    assert (cat == 'GC_LV' and hi == lo and (lo-0xac00)%28==0) or (cat == 'GC_LVT' and hi-lo==26 and (lo-0xac00)%28==1)
first, last = hangul[0][0], hangul[-1][0]
assert last-first+1 == len(hangul) == 798
assert rows[first][0] == 0xac00 and rows[last][1] == 0xd7a3
rows[first:last+1] = [(0xac00,0xd7a3,'GC_LV')]
assert all(hi-lo < 65536 for lo,hi,cat in rows)
def remap(i):
    return min(i, first) if i <= last else i - (last - first)
def const_array(name, ty, words, width):
    return 'const '+name+': &['+ty+'] = &[\n'+ '\n'.join('        '+', '.join(words[i:i+width])+',' for i in range(0,len(words),width))+'\n    ];'
array = const_array('grapheme_cat_table', '(char, u16, GraphemeCat)', [
    "('\\u{"+f'{lo:x}'+"}', "+str(hi-lo)+", "+cat+")" for lo,hi,cat in rows
],3)
body = table.sub(lambda _:array, body)
index = re.compile(r'const grapheme_cat_lookup: &\[u16\] = &\[(.*?)\];', re.S)
indices = [int(s) for s in re.findall(r'\d+', index.search(body)[1])]
body = index.sub(lambda _:const_array('grapheme_cat_lookup','u16',[str(remap(x)) for x in indices],15),body)
body = body.replace('1612..1618',f'{remap(1612)}..{remap(1618)}')
body = body.replace('        // Perform a quick O(1) lookup','''        let scalar = c as u32;
        if (0xAC00..=0xD7A3).contains(&scalar) {
            let trailing = (scalar - 0xAC00) % 28;
            return if trailing == 0 {
                (scalar, scalar, GC_LV)
            } else {
                let lv = scalar - trailing;
                (lv + 1, lv + 27, GC_LVT)
            };
        }
        // Perform a quick O(1) lookup''')
body = body.replace('r: &[(char, char, GraphemeCat)]','r: &[(char, u16, GraphemeCat)]').replace('match r.binary_search_by(|&(lo, hi, _)| {','match r.binary_search_by(|&(lo, len, _)| {\n            let (lo, hi, c) = (lo as u32, lo as u32 + u32::from(len), c as u32);')
body = body.replace('(lower as u32, upper as u32, cat)','(lower as u32, lower as u32 + u32::from(upper), cat)').replace('r[idx-1].1 as u32 + 1','r[idx-1].0 as u32 + u32::from(r[idx-1].1) + 1')
tables.write_text(source[:start] + body + source[end:])
