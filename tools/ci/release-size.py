"""Account for each byte of a stripped native release and attribute its main text."""

import argparse
import hashlib
import json
import re
import struct
import subprocess
from collections import Counter
from pathlib import Path


def c_string(data):
    return data.split(b"\0", 1)[0].decode()


def elf_layout(data):
    (phoff, shoff) = struct.unpack_from("<QQ", data, 32)
    ehsize, phsize, phnum, shsize, shnum, strings = struct.unpack_from("<6H", data, 52)
    regions = [("ELF header", 0, ehsize, "headers"),
               ("program headers", phoff, phsize * phnum, "headers"),
               ("section headers", shoff, shsize * shnum, "headers")]
    entries = [struct.unpack_from("<IIQQQQ", data, shoff + i * shsize) for i in range(shnum)]
    strtab = entries[strings][4]
    text = None
    for name_index, section_type, _, addr, offset, size in entries:
        if section_type == 8 or not size:  # SHT_NOBITS has no file contents.
            continue
        name = c_string(data[strtab + name_index:data.index(0, strtab + name_index) + 1])
        group = "other sections"
        if name == ".text":
            text = (addr, size)
            group = "text"
        elif name == ".rodata":
            group = "rodata"
        elif name == ".data.rel.ro":
            group = "relro data"
        regions.append((name, offset, size, group))
    return regions, text


def macho_layout(data):
    ncmds, sizeofcmds = struct.unpack_from("<II", data, 16)
    regions = [("header and load commands", 0, 32 + sizeofcmds, "headers")]
    pos = 32
    text = None
    for _ in range(ncmds):
        cmd, cmdsize = struct.unpack_from("<II", data, pos)
        if cmd == 0x19:  # LC_SEGMENT_64
            segment = c_string(data[pos + 8:pos + 24])
            offset, size = struct.unpack_from("<QQ", data, pos + 40)
            nsects, = struct.unpack_from("<I", data, pos + 64)
            if segment == "__LINKEDIT":
                regions.append((segment, offset, size, "linkedit"))
            for i in range(nsects):
                sec = pos + 72 + 80 * i
                name = c_string(data[sec:sec + 16])
                addr, size, offset = struct.unpack_from("<QQI", data, sec + 32)
                flags, = struct.unpack_from("<I", data, sec + 64)
                if flags & 0xff in (1, 0x0c, 0x12) or not size:  # zero-fill
                    continue
                group = "other sections"
                if (segment, name) == ("__TEXT", "__text"):
                    text = (addr, size)
                    group = "text"
                elif segment == "__TEXT" and (
                    name in ("__const", "__cstring", "__ustring") or name.startswith("__literal")
                ):
                    group = "rodata"
                elif (segment, name) == ("__DATA_CONST", "__const"):
                    group = "relro data"
                regions.append((segment + "," + name, offset, size, group))
        pos += cmdsize
    return regions, text


def map_symbols(source, macho, bounds):
    start, size = bounds
    if macho:
        section_table, live = source.split("# Symbols:\n", 1)
        section = re.search(r"^(0x\w+)\s+(0x\w+)\s+__TEXT\s+__text$", section_table, re.M)
        if not section or tuple(int(field, 16) for field in section.groups()) != bounds:
            raise ValueError("Apple linker map and binary text bounds differ")
        text = live.partition("# Dead Stripped Symbols:")[0]
        for row in re.finditer(r"^(0x\w+)\s+(0x\w+)\s+\[\s*\d+\]\s+(.*)$", text, re.M):
            addr, length = (int(field, 16) for field in row.groups()[:2])
            if start <= addr < start + size and length:
                yield addr, length, row[3].removeprefix("_")
    else:
        in_text = False
        for line in source.splitlines():
            row = re.match(r"^\s*([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)\s+\d+( +)(\S.*)$", line)
            if not row:
                continue
            addr, length = int(row[1], 16), int(row[2], 16)
            # ld.lld aligns output sections, input sections and symbols in
            # separate fixed columns following the decimal alignment field.
            indent = len(row[3])
            if indent == 1:
                in_text = row[4] == ".text"
                if in_text and (addr, length) != bounds:
                    raise ValueError("ELF linker map and binary text bounds differ")
            elif in_text and indent >= 17 and length:
                yield addr, length, row[4]


def demangle(names):
    # Both Xcode LLVM c++filt and Ubuntu GNU c++filt understand Rust v0.
    proc = subprocess.run(["c++filt", "-n"], text=True, input="\n".join(names) + "\n",
                          capture_output=True, check=True)
    result = []
    for raw, name in zip(names, proc.stdout.splitlines(), strict=True):
        if raw.startswith("_R") and name == raw:
            raise ValueError("c++filt could not demangle Rust symbol " + raw)
        # GNU prints crate disambiguators. These change with dependency hashes.
        name = re.sub(r"(?<=[a-zA-Z0-9_])\[[0-9a-f]{4,16}\](?=::|[<> ,]|$)", "", name)
        name = re.sub(r"::h[0-9a-f]{16}$", "", name)
        result.append(name)
    return result


def group_name(name):
    module = re.match(r"^<?(?:&(?:mut )?)?(tonari::[A-Za-z0-9_]+|[a-zA-Z0-9_]+)::", name)
    if module:
        return module[1]
    if name.startswith("OUTLINED_FUNCTION_"):
        return "compiler outlined functions"
    return "other symbols"


def native_layout(data):
    macho = data[:4] == b"\xcf\xfa\xed\xfe"
    if not macho and data[:6] != b"\x7fELF\x02\x01":
        raise ValueError("expected a native little-endian ELF64 or 64-bit Mach-O binary")
    regions, bounds = (macho_layout if macho else elf_layout)(data)
    if not bounds:
        raise ValueError("missing main text section")
    return macho, regions, bounds


def capture(binary, linker_map):
    data = binary.read_bytes()
    macho, regions, bounds = native_layout(data)
    sections, groups = Counter(), Counter()
    end = 0
    for name, start, size, group in sorted(regions, key=lambda r: r[1]):
        if start < end or start + size > len(data):
            raise ValueError("invalid file region " + name)
        groups["padding and gaps"] += start - end
        sections[name] += size
        groups[group] += size
        end = start + size
    groups["padding and gaps"] += len(data) - end
    sections["padding and gaps"] = groups["padding and gaps"]
    assert sum(sections.values()) == sum(groups.values()) == len(data)

    rows = sorted(map_symbols(linker_map.read_text(errors="replace"), macho, bounds),
                  key=lambda row: (row[0], -row[1], row[2]))
    if not rows:
        raise ValueError("no live text symbols in linker map")
    names = demangle([name for _, _, name in rows])
    symbols, modules = Counter(), Counter()
    end = bounds[0]
    for (start, size, _), name in zip(rows, names, strict=True):
        # Count folded aliases only once. Give equal-range aliases to the
        # lexicographically first raw name and retain uncovered alignment bytes.
        if start < bounds[0] or start + size > sum(bounds):
            raise ValueError("text symbol extends outside section " + name)
        used = max(0, start + size - max(end, start))
        if used:
            symbols[name] += used
            modules[group_name(name)] += used
        end = max(end, start + size)
    missing = bounds[1] - sum(symbols.values())
    modules["unattributed text"] = missing
    return dict(format="Mach-O" if macho else "ELF", total=len(data),
                sha256=hashlib.sha256(data).hexdigest(), groups=groups, sections=sections,
                text_modules=modules, text_symbols=symbols, unattributed_text=missing)


def compare(before, after):
    print("file bytes\tbefore\tafter\tdelta")
    print(f"total\t{before['total']}\t{after['total']}\t{after['total'] - before['total']:+d}")
    for field in ("groups", "sections", "text_modules", "text_symbols"):
        old, new = before[field], after[field]
        keys = sorted(set(old) | set(new))
        rows = [(k, old.get(k, 0), new.get(k, 0), new.get(k, 0) - old.get(k, 0)) for k in keys]
        if field in ("groups", "sections"):
            tables = [(field, rows)]
        else:
            tables = [(field + " largest", sorted(rows, key=lambda r: -r[2])[:30]),
                      (field + " growth", sorted((r for r in rows if r[3] > 0), key=lambda r: -r[3])[:30]),
                      (field + " savings", sorted((r for r in rows if r[3] < 0), key=lambda r: r[3])[:30])]
        for title, table in tables:
            print(f"\n{title}\tbefore\tafter\tdelta")
            for k, a, b, diff in table:
                print(f"{k}\t{a}\t{b}\t{diff:+d}")


# Whole-file limits for native packages, in decimal bytes.
RELEASE_LIMITS = {"Darwin": 2_500_000, "Linux": 3_000_000}

# The two targets with native before/after PR measurements.
SIZE_TARGETS = {
    "aarch64-apple-darwin": {"system": "Darwin", "cap": 2_000_000, "goal": 1_900_000},
    "x86_64-unknown-linux-musl": {"system": "Linux", "cap": 2_700_000, "goal": 2_500_000},
}


def check_release_size(system, size):
    limit = RELEASE_LIMITS[system]
    if size > limit:
        raise SystemExit(f"{system} executable is {size:,} bytes, exceeding the "
                         f"{limit:,}-byte release limit by {size - limit:,} B.")


def shipping_sizes(binary):
    data = binary.read_bytes()
    macho, _, (_, text_size) = native_layout(data)
    if macho and struct.unpack_from("<I", data, 4)[0] == 0x0100000C:
        return "aarch64-apple-darwin", len(data), text_size
    if not macho and struct.unpack_from("<H", data, 18)[0] == 62:
        return "x86_64-unknown-linux-musl", len(data), text_size
    raise ValueError("expected an arm64 Mach-O or x86-64 Linux release")


def pr_size_report(before, after, base_sha, merge_sha):
    target, old_file, old_text = before
    new_target, new_file, new_text = after
    if new_target != target:
        raise ValueError("base and merge executables target different platforms")
    limits = SIZE_TARGETS[target]
    cap, goal = limits["cap"], limits["goal"]
    release_limit = RELEASE_LIMITS[limits["system"]]
    text_section = "__TEXT,__text" if target == "aarch64-apple-darwin" else ".text"
    rows = [
        ("Whole executable", old_file, new_file),
        (f"`{text_section}`", old_text, new_text),
        (f"Headroom to {release_limit:,}-byte release limit", release_limit - old_file, release_limit - new_file),
        (f"Headroom to {cap:,}-byte guideline (negative = over)", cap - old_file, cap - new_file),
        (f"Remaining reduction to {goal:,}-byte goal", max(0, old_file - goal), max(0, new_file - goal)),
    ]
    lines = [f"## Shipping size on `{target}`", "",
             f"PR target `{base_sha}` and proposed merge `{merge_sha}`.", "",
             "| Measurement (bytes) | Target | Merge | Change |", "|---|---:|---:|---:|"]
    lines.extend(f"| {label} | {old:,} | {new:,} | {new - old:+,d} |" for label, old, new in rows)
    warning = None
    if new_file > cap:
        status = "crosses" if old_file <= cap else "remains above"
        warning = (f"The proposed merge {status} the {cap:,}-byte maintenance cap "
                   f"on {target} and exceeds it by {new_file - cap:,} bytes. "
                   "Record the measured performance gain and its timing, or the regression case this PR fixes.")
        lines.extend(["", "**Advisory.** " + warning])
    return "\n".join(lines), warning


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check", help="enforce the release limit on the staged executable")
    check.add_argument("system", choices=RELEASE_LIMITS)
    check.add_argument("binary", type=Path)
    for name in ("capture", "compare", "report"):
        command = commands.add_parser(name)
        command.add_argument("first", type=Path)
        command.add_argument("second", type=Path)
        if name == "report":
            command.add_argument("--base-sha", required=True)
            command.add_argument("--merge-sha", required=True)
            command.add_argument("--summary", type=Path)
    args = parser.parse_args()
    if args.command == "check":
        check_release_size(args.system, args.binary.stat().st_size)
    elif args.command == "capture":
        print(json.dumps(capture(args.first, args.second), sort_keys=True, indent=2))
    elif args.command == "compare":
        compare(*(json.loads(path.read_text()) for path in (args.first, args.second)))
    else:
        candidate = shipping_sizes(args.second)
        report, warning = pr_size_report(shipping_sizes(args.first), candidate, args.base_sha, args.merge_sha)
        print(report)
        if args.summary:
            with args.summary.open("a") as summary:
                print(report, file=summary)
        if warning:
            print("::warning title=Shipping size exceeds maintenance cap::" + warning)
        target, size, _ = candidate
        check_release_size(SIZE_TARGETS[target]["system"], size)
