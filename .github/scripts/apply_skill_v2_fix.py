#!/usr/bin/env python3
"""Client Sacrificial target filter: RegistryName needs .as_str() to compare
with "minecraft:player". Idempotent."""
import pathlib
import sys

p = pathlib.Path("src/lib.rs")
s = p.read_text(encoding="utf-8")

old = 'if entity.kind(host).and_then(|k| k.id(host)).map_or(false, |id| id == "minecraft:player") {'
new = 'if entity.kind(host).and_then(|k| k.id(host)).map_or(false, |id| id.as_str() == "minecraft:player") {'

if new in s:
    print("skill v2 fix already applied")
    sys.exit(0)
if s.count(old) != 1:
    print("anchor count %d (expected 1)" % s.count(old))
    sys.exit(1)
s = s.replace(old, new)
p.write_text(s, encoding="utf-8")
print("skill v2 fix applied")
